# Steer — add-turn-service

Orchestrator record for the amendment of 2026-12-01, over the send-back `reviews/2026-11-25-advise.md`, extended 2026-12-02 with the parent's choices after `reviews/2026-12-02-architecture-10bc095f.md`. The contract stays **not accepted**. No product code, no host, no DNS, no install, no firewall, no service, no certificate, no deploy. Production enable is unanswered. A fresh advise (Astra) is owed.

## What Duke decided (2026-11-25), recorded exactly

Duke's reply, "sounds good. dns is set. also for rtc.", was recorded on `mjolnir-rurh.10` as accepting the advise's five recommendations:

1. TURN credentials go to an operator list of owner ids until appropriate TURN metering.
2. Guests and the host are not TURN clients. The kernel filter covers the whole daemon uid. No source-port-3478 exemption.
3. Keep eturnal with a reaper. `strict_expiry` alone is insufficient. Confirm against the allocation-limit spike numbers.
4. The username carries expiry, class and owner only. Room and participant go in the mint log.
5. Host-wide cap 25 Mbit/s.

## Parent decisions, 2026-12-02

Recorded as the parent's choices under its in-scope authority, adopting the independent architecture review at `23fe56bd` (Astra, send-back on F1–F3, read at `10bc095f`). They are not Duke's words and do not replace the quote above. D4 is not re-opened.

- **F1 = C.** An open-room mint omits TURN entirely. `c2` stays reserved. Future A, `<expiry>:c2.<owner>`, is a separate contract that needs explicit parent adoption, an amendment of `add-open-room-kind` D5 and the `.10.1` handoff, and review. No other lane is edited here.
- **F2.** The pre-start whole-uid filter is retained. The control strategy is PROPOSED: a dedicated control caller uid with the cookie only, a pinned loopback endpoint, and a narrowly verified reply-direction allowance. It needs an isolated feasibility run. No blanket loopback accept, no generic `ESTABLISHED` accept ahead of the drops, no 3478 exemption. "This lab ruleset failed" replaces "refuted". A daemon that cannot start or be controlled is unavailable with the filter intact.
- **F3.** The review's cleanup policy: more than 10 allocations per owner summed across usernames and classes evicts every exact username of that owner; sweeps start at most 60 s apart; 5 s total transaction; 5 s independent stop; stale at 65 s; a proposed 70 s post-expiry window, measured later. Bounded cleanup, not an instant quota and not fairness. The allowlist and readiness file contracts are the author's routine choices.
- **Cap.** All public egress of the daemon uid (peer-bound, client-bound including UDP 3478, control replies) in one shared 25 Mbit/s budget, no port exemption, a proposed burst, a measurement gate.
- **Correction.** The removed-secret Refresh answer `438 Stale Nonce` was not retried on the new nonce, so it is not a final rejection.
- **Gates.** The F2 feasibility run is a small pre-implementation gate. The ufw, reboot, flood, TCP and browser items are release gates after implementation. They are separate.

### Parent decisions, 2026-12-02, second review (`reviews/2026-12-02-architecture-ebb2b2d9.md`)

Recorded as the parent's choices, after reading the full review at `b4bffdd8`. Not Duke's words. The review sent back with minimal documentation amendments R1–R3 and a bounded F2 probe.

- **R1, finite policy.** One list snapshot, one disconnect per distinct username, one fresh verification within the 5 s, **zero cleanup retries**. Verify no expired username, no session for the target owner (a new username included), no owner over 10. A violation fails the host closed. A **second** over-limit observation of the same owner within one daemon activation fails closed without another cleanup. A bounded set of 1,024 owners, no reset by a clean sweep, state loss or overflow fails closed, reset only by an explicit new activation.
- **R2, readiness lifecycle.** `BOOTSTRAPPING` for 60 s with inbound closed, then `READY` only on the first sweep success, `FAILED` latched. Activation identity per daemon start plus boot. Invalidate before start, stop and restart. Old workers never write the current file. Strict `0 <= age < 65,000 ms`, absolute `CLOCK_BOOTTIME` (suspend-aware), used consistently. The watchdog's 5 s includes polling, scheduling and the firewall operation, and if the firewall step fails the cgroup and sockets are still terminated by the deadline, with the egress table retained. All files are validated: symlinks, the opened descriptor, parents, count bounds, and allowlist duplicates counted before deduplication.
- **R3.** The control uid gets a protected cookie copy or trusted capability, not the controller. ADR equality is owner, class, **expiry** and signing secret, and logs identify a set, never one allocation.
- **F2 probe.** The review's exact bounded probe is recorded in `spikes/f2-feasibility-probe.md` as a specification. **Not run.** The architecture acceptance review stays pending, separately.
- **Judgement calls I made, for the reviewer to check.** The two-second forward allowance and the one-second lower allowance in the clock comparison (superseded in form by the third review below, but the numbers remain mine to be checked), the 2-second firewall sub-timeout inside the 5, the activation lock mechanism, the oneshot start-timeout enforcement of the transaction deadline, and the file shapes (nine fields, 15-digit numbers). All are tagged [A] in `design.md`.

### Parent decisions, 2026-12-02, third review (`reviews/2026-12-02-architecture-be546944.md`)

Recorded as the parent's choices after reading the review at `b9597e3f`. Not Duke's words. R1 and R3 are resolved. Only R2a and R2b remained, and both are applied. The documentation contract may be accepted conditionally on F2. That is not Gate A and not the product, and F2 is still not run.

- **R2a, conservative explicit clock comparison.** Pass only when `max(0, floor(BOOTTIME_delta_ms/1000) - 1) <= Unix_delta_s <= floor(...) + 2`, which allows whole-second sampling and truncation skew and keeps the two-second forward allowance. No absolute-difference test. The comparison is **not** a claim to detect every step. A step that keeps the Unix delta inside the window passes. The earlier all-discontinuity wording is removed, and the 70 s target holds only for a progressing host clock and is measured later. Example that must fail: sweep at Unix 1000, 30 s of BOOTTIME later the wall clock reads 1010, `10 < 29`. The comparison is applied by the mint (current against the readiness sweep start) and by an independent watchdog, first against an **activation anchor** that a sweep never rebases (**superseded 2026-12-02 by the watchdog's own previous successful sample, below**). A deviation latches `FAILED`.
- **R2b, deadline independent of shutdown and lock waits.** The sweep is a foreground oneshot that stays `activating` through verification **and** publication, `TimeoutStartSec=5`, `TimeoutStartFailureMode=kill`, no extra `TimeoutStopSec` grace. An independent `CLOCK_BOOTTIME` watchdog deadline is armed at start plus 5 **before** dispatch, and the stop completes within an additional 5 s without waiting for worker exit, post-stop hooks or the publication lock. Publication checks the deadline and the activation and state under the lock. The failure path does not wait for the lock. Recovery quiesces old sweep and control processes first, or the service stays unavailable. Systemd behavior is documented semantics, not a host observation.

**Concern raised for the parent (answered by the fourth decision above).** A fixed activation anchor is compared against ordinary NTP slew. At 500 ppm the wall clock drifts one second from BOOTTIME in about 33 minutes, so the window's slack is gone in roughly an hour, and in hours to a day at a typical tens of ppm. A trip is fail closed (host-wide stop until an explicit new activation), which is the conservative choice made, but it would likely stop a healthy long-lived daemon. If the parent wants a different design, the options are a watchdog-owned rolling previous sample (never a sweep's) or a proportional slew allowance. The instruction was to explain before changing a bound, so the chosen bounds are unchanged and the drift is recorded in `design.md` and the delta's limits.

**Judgement calls added by this pass, for the reviewer:** the failure latch (an atomic create that does not need the publication lock) and the mint treating it as not ready; the sweep unit's own cgroup as the quiescence boundary; the anchor stored in root state outside the sweep's reach (replaced by the watchdog's previous-sample state, same reach).

### Parent decisions, 2026-12-02, fourth (clock progress)

Recorded as the parent's choice, answering the concern raised under the third review. **It supersedes the fixed activation anchor** chosen there. Not Duke's words.

- **Watchdog-owned previous sample, not a fixed anchor.** So legitimate NTP slew does not accumulate into a false failure. Each bounded watchdog sample compares the current (Unix, BOOTTIME) pair with its **own previous successful sample** using the same `max(0, f-1) <= u <= f+2` bounds. A failed comparison latches `FAILED` and **never rebases**. A sweep cannot write or rebase the sample. A new activation initializes it.
- **Cadence.** At most 1 s between samples, polling and jitter **included**. It adds no second after any existing deadline.
- **Limits stated.** Sample detection is limited and does not catch all clock steps. A negative Unix delta always fails. There is no proportional or cumulative allowance, so slow drift is not detected. A watchdog that stops making progress is covered by an independent service-manager failure policy (`WatchdogSec=`, the daemon unit bound to the watchdog unit), documented and not observed. The mint's comparison stays current against a recent sweep start inside the 65 s window.
- **Example.** The 20 s backward step (sweep 1000, BOOTTIME +30 s, wall 1010) fails at the watchdog's next sample even if a sweep rebase is attempted, because the watchdog compares its own previous sample and finds a negative delta.
- **Unchanged.** Activation identity, readiness fencing, the 5 s deadlines, the 70 s target (conditional on a progressing clock, measured later).
- **Judgement call for the reviewer:** I added no timing claim for the watchdog-failure path beyond the service manager's own, and I tagged the `WatchdogSec=` and bound-unit pairing [A].

## Orchestrator rules for this pass

- Parent goal "finish autonomous and meter": `mjolnir-rurh.4` is closed and folded as `relay-metering`, **MoQ only**. That does not remove the TURN allowlist (1) or the cap (5). They stay until a TURN-specific meter is specified and Duke approves it. `relay-metering` has no TURN content.
- The amendment adds no policy. Each statement in `design.md` carries a tag: Duke, a send-back required change, a spike observation, **[A]** (proposed here to make a rule testable) or **OPEN**.
- Open-room credentials are not issued. Duke's decision 4 is not overridden. `mjolnir-rurh.10.1` is answered with a collision statement and a proposal, below.
- Writes are limited to TURN documents, ADR 0018 and bead notes. `add-open-room-kind`, the C2 crypto and native work are not touched.

## What the amendment changed

- `design.md`, `specs/turn-service/spec.md`, `tasks.md`, `proposal.md`, ADR 0018 rewritten to the decisions and the repair. `docs/plans/webrtc-turn-sfu.md` carries a banner and bracketed markers on the superseded lines. The plan is not rewritten.
- The spike verdict was already current through the Framework rerun and is not edited.
- The stale text this removes: the room/participant username, the `g1` label, the port-keyed kernel rule, rules-after-active, 100 Mbit/s, "`strict_expiry` ends refresh", the 600 + 60 s overlap, "reload not known", "DNS has no A record", "scope is the gate", "caps arrive with `.4`".

## Repair map, send-back finding to where it went

| Finding | Where | State |
|---|---|---|
| B1 lifecycle | spec "egress filter", design "Lifecycle invariant" | Pre-start retained. One lab ruleset failed; control path PROPOSED and pending an isolated feasibility run (F2). |
| B2 kernel rule | same | Whole uid, own table, no port. Gaps stated: no ufw-active run, no reboot, no broadcast. Old S2 evidence reworded to what ran. |
| B3 per-owner bound | D1, D3, design "Reaper", spike table | Allowlist plus the adopted cleanup policy (F3), made finite by R1 (zero cleanup retries, two observations per owner per activation). Bounded cleanup, not a quota. |
| B4 rotation overlap | spec "Rotation" | Longest credential life (3600) + 60 s, emergency replacement. |
| B5 half-configured mint | spec "Credentials" | Defined as a file read on every mint. Any fault omits `ice_servers`. |
| B6 IPv6 | spec "egress filter" | In the spec, with a scenario. Address-family list owed. |
| M1 expiry number | design, Limits | 600 s is the Allocate grant for every request tested. Refresh grant **not measured**. Client-side LIFETIME sentence removed. |
| M2 artefact | spec "service" | Tarball, version, SHA-256. Behaviour replaces `STUN_SERVICE=false`. Production-host run owed. |
| M3 inbound, failed enable, TCP | spec | Added with scenarios. |
| M4 "proven" overreach | tasks | Reworded to what ran. Probes added or owed. |
| M5 DNS | design, ADR | Stated as Duke's report. **Not looked up.** |
| M6 non-behaviour SHALLs | spec | Moved to `## Limits`. Cap and distribution scenarios added. |
| M7 labels in clear, `g1` shape | D4 | Labels gone. One `g1` shape. |
| M8 sandbox | spec | Written. Numbers owed from measurement. |
| M9 secret | spec, design | Length, source, owner and mode check, YAML byte-identical test. |
| M10 same-host edge | design "Not covered" | Stated, with the per-address consequence. |
| L1 unauthenticated answers | design, Limits | Sizes recorded (1.57×, 3.29×). Memory under flood not measured. Whole-uid drop covers replies to spoofed guest sources. |
| L2 conntrack | design "Not covered" | Not addressed. No mitigation chosen. |
| L3 modules, logs | spec | `modules: {}` required. Client addresses in the journal not addressed. |
| L4 overlap at deploy only | design, Limits | Recorded as a limit. |
| L5 route details | spec, design | Written, tagged **[A]**. |
| Advise decision 6 | ADR D6–D8 | Carried as recommendations, not confirmed. |
| Advise decision 7 | ADR D10, tasks | Unanswered. |

## `mjolnir-rurh.10.1` — the open-room collision

`add-open-room-kind` D5 (`design.md:55`, `tasks.md:56`, `:69`) expects TURN class `c2` as `<unix>:c2.<owner>.<room>.<participant>`, with equal-expiry sibling inequality and a collision test. Duke's decision 4 makes the username `<unix>:<class>.<owner>`. Five concrete conflicts, in `design.md` "Open-room TURN identity": the `c2` grammar cannot be minted; sibling inequality holds across kinds only (same-kind rooms and participants collide to a byte-identical credential); the root `t/<owner>/~open/<room>` cannot be a username segment; this change's old text handed an open room a `c1`; and the bead says "encoding" that D4 removed.

Held: the room mint gives an open room no TURN credential. `c2` is reserved, not minted.

## Forks — answered 2026-12-02

- **F1.** Options were A (`c2` as a class letter), B (`c2` carries room and participant), C (no TURN for open rooms). Answered **C**. A stays a compatible future contract. B needs an explicit change to D4 and is not recommended.
- **F2.** Options were a (pin the control path), b (weaken to "before reachable"), c (Pion). Answered: keep the pre-start filter and investigate a. Option b as I first wrote it is **withdrawn**: an absent public ACCEPT rule is not a quarantine (ufw's loopback and established accepts and guest paths defeat it), and starting unfiltered on the ordinary host network is rejected. A quarantine would need a concrete, separately reviewed barrier design. c is a new daemon decision only after the control path fails.
- **F3.** Answered by the adopted cleanup policy. My starting number, 10, matched the review's.

## Owed, in order

1. **Gate A.** Documents reconciled (this commit). The isolated F2 feasibility run is **pending** (Framework offline). Then a fresh independent architecture review, with F2 marked pending and nothing claimed accepted.
2. **Gate B**, after implementation: offline tests; production-like host lab; lifecycle with ufw active; measurements; TCP 3478 and the browser journey.
3. Future A for `mjolnir-rurh.10.1` has its own pre-issuance gate.
4. Only then does the production question go to Duke.

## Not done in this pass

- No test, build, retry or lab run. Pre-architecture, none is owed. The recorded spikes are cited as run, each with its limit. The Framework laptop was offline, so the F2 feasibility run is pending.
- No host contacted, no DNS lookup, no install, no firewall change, no service, no certificate, no deploy.
- No edit to `add-open-room-kind`, the C2 crypto or native work, or `native/`.

## Parent watchdog-loss bound (supersedes the unbounded manager exception)

The parent adopts the R2c repair from review `942b1215`: watchdog progress timeout
2 s, SIGKILL without core-dump grace, progress-only heartbeats at most 500 ms
apart; daemon BindsTo+After watchdog and stop timeout 1 s; control-group kills,
SendSIGKILL, no automatic restart or blocking failure hooks. Total detection,
dispatch, scheduling and daemon/socket termination must fit 5 s. Egress stays
and recovery is explicit. This is required and unmeasured; F2 and release gates
remain open. It is an orchestrator choice, not a historical Duke quotation.
