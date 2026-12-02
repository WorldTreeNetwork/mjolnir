# Steer — add-turn-service

Orchestrator record for the amendment of 2026-12-01, over the send-back `reviews/2026-11-25-advise.md`. The contract stays **not accepted**. No product code, no host, no DNS, no install, no firewall, no service, no certificate, no deploy. Production enable is unanswered. A fresh advise (Astra) is owed.

## What Duke decided (2026-11-25), recorded exactly

Duke's reply, "sounds good. dns is set. also for rtc.", was recorded on `mjolnir-rurh.10` as accepting the advise's five recommendations:

1. TURN credentials go to an operator list of owner ids until appropriate TURN metering.
2. Guests and the host are not TURN clients. The kernel filter covers the whole daemon uid. No source-port-3478 exemption.
3. Keep eturnal with a reaper. `strict_expiry` alone is insufficient. Confirm against the allocation-limit spike numbers.
4. The username carries expiry, class and owner only. Room and participant go in the mint log.
5. Host-wide cap 25 Mbit/s.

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
| B1 lifecycle | spec "egress filter", design "Lifecycle invariant" | Invariant written. **Mechanism refuted in the lab and open (F2).** |
| B2 kernel rule | same | Whole uid, own table, no port. Gaps stated: no ufw-active run, no reboot, no broadcast. Old S2 evidence reworded to what ran. |
| B3 per-owner bound | D1, D3, design "Reaper", spike table | Allowlist plus reaper recorded. **Number and action open (F3).** |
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

## Forks for the parent (not for Duke yet)

**F1 — the `c2` mapping.** Options:
- **A. `c2` is a class letter only, `<unix>:c2.<owner>`.** Cross-kind inequality is the only separation. Root and room go to the mint log. Honors D4. Needs the owner of `add-open-room-kind` to amend D5 and `tasks.md:56`, `:69` to match, and needs Duke or the parent to confirm that TURN's kind separation is class-level. Architect's proposal.
- **B. `c2` alone carries `.room.participant`.** Keeps D5 as written, partly overrides D4, and puts open room names and participant labels in clear on the wire and in the journal. Needs Duke's explicit word.
- **C. No TURN for open rooms.** The current held state. Cost: an open-room participant behind a restrictive NAT has no relay candidate.
- Architect's order: stay on C now, take A at the fresh review, B only if Duke asks for it.

**F2 — readiness under the whole-uid table (R-1).** The lab: loading the table in `ExecStartPre` kept the beam from binding, and `eturnalctl` said the node was down. A TCP 3470 accept is not enough. Options:
- **a. Pin distribution to one loopback port** and let the table pass exactly the loopback traffic the daemon needs, found by a spike. Keeps the advise's ordering (table before process). Unverified that eturnal runs on a pinned port and that nothing else is needed.
- **b. Weaken the invariant from "table before process" to "table before the daemon is reachable".** Start the daemon with no inbound opening, install the table, then open 3478 and the relay range. Reboot is safe because the openings are added by the unit. Cost: the daemon runs briefly unfiltered; a local client or a guest that can reach `:3478` through the INPUT chain in that window could allocate. That departs from the advise's required change 1, so it needs the fresh advise to accept it.
- **c. Switch to the Pion daemon**, which has no Erlang distribution. Cost: about 500 lines we own, S1 and S2 rerun. Gains exact quota and a hard lifetime (which also answers F3).
- Architect's order: a first (spike it), b if a fails and the advise accepts the weaker invariant, c if both fail.

**F3 — reaper parameters.** Open: the per-owner allocation number, the cadence (the advise says about once a minute), what the reaper does at the bound beyond evicting a whole username (the only granularity `disconnect` has), and whether reaper liveness belongs in "configured". Architect's starting point: 10, which is eturnal's own compiled `max_allocations` number and the figure the old design cited; one-minute cadence; reaper failure visible in the journal and not part of "configured". None of it is Duke's. Pick before the fresh advise so it can look at real numbers.

## Owed, in order

1. Answer F2, then F3, then F1 (F1 can wait; it is held).
2. The lab spikes listed in `tasks.md` (kernel filter with ufw active and after reboot, the tarball on a production-like host, the cap, the Refresh grant, flood memory, address-family restriction, amended usernames, the two unprobed ranges, TCP 3478 client).
3. Fresh advise by Astra over the amended contract and those results.
4. Browser journey on a test install, relay-only ICE, from another network.
5. Then, and only then, the production question goes to Duke.

## Not done in this pass

- No test run. Pre-architecture, none is owed. The recorded spikes are cited as run, each with its limit.
- No host contacted, no DNS lookup, no install, no firewall change, no service, no certificate, no deploy.
- No edit to `add-open-room-kind`, the C2 crypto or native work, or `native/`.
