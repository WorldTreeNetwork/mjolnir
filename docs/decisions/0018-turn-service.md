# ADR 0018 — TURN service

**Status:** Draft, amended 2026-12-01 and 2026-12-02. **Not accepted.** Duke accepted five recommendations on 2026-11-25 (D1–D5 below). The parent recorded choices on F1–F3 and the cap on 2026-12-02, adopting the independent architecture review. The rest is the architect's text and the send-back repair. Documentation is ready for a fresh independent architecture review **except** the F2 control path, which is PROPOSED and pending an isolated feasibility run (the Framework laptop was offline). Production enable is unanswered.
**Change:** [`add-turn-service`](../../openspec/changes/add-turn-service/proposal.md)
**Spikes:** [`verdict`](../../openspec/changes/add-turn-service/spikes/verdict.md)
**Review:** [`2026-11-25-advise`](../../openspec/changes/add-turn-service/reviews/2026-11-25-advise.md) (send-back), [`2026-12-02-architecture-10bc095f`](../../openspec/changes/add-turn-service/reviews/2026-12-02-architecture-10bc095f.md) (send-back on F1–F3), [`steer`](../../openspec/changes/add-turn-service/steer.md)
**Plan:** [`webrtc-turn-sfu.md`](../plans/webrtc-turn-sfu.md) nodes A and B. Where the plan and this ADR disagree, this ADR and the change win; the plan marks its superseded lines.

## One screen

1. `mjolnir-turn` is eturnal 1.12.3, the official glibc tarball, hash-pinned, its own user and unit. Not the gateway, not the relay, not a guest.
2. Off until `:turn_enabled` and `:turn_host` are set. `deploy.sh --turn` is the only install and remove path.
3. UDP and TCP 3478. Relay UDP 61000–65535, above the kernel ephemeral range 32768–60999. No 5349. No TCP 443. No IPv6. No TCP relaying.
4. The controller mints TURN REST credentials. The username is `<expiry>:<class>.<owner>` and no more. Only owners on an **operator list** get one. Room mint grows `ice_servers` for a listed owner on a protected room. General use is `POST /api/turn/credentials`, scope `turn:relay`, and the list.
5. Two egress filters. The daemon's peer blacklist, and a netfilter table of its own, installed before the daemon starts, that drops everything the daemon's **whole uid** sends to local, broadcast, multicast and the written private ranges, and all IPv6, with **no source-port-3478 exemption**, no blanket loopback accept and no generic established accept. A host-wide **25 Mbit/s** cap on **all public egress of that uid** and a **sweep and watchdog** ride the same flag.
6. The shared secret is root-only and is not the relay signing key. Rotation overlaps two secrets for the longest credential life plus 60 s. A live allocation survives the reload (observed).
7. eturnal enforces no allocation bound and offers no lifetime ceiling (observed). `strict_expiry` stops Refresh and a new Allocate. The sweep is bounded cleanup in one transaction with zero cleanup retries: more than 10 allocations per owner, summed across usernames and classes, evicts every username of that owner, and a second over-limit observation of the owner in one activation fails the host closed. It is not an instant quota. A failed sweep stops the daemon with the filter intact.
8. Open-room TURN credentials are held (`c2` is reserved, not minted). Future A, `<expiry>:c2.<owner>`, has its own pre-issuance gate.
9. Do not enable on production until a fresh advise accepts this text, a browser on another network has relayed through a test install, and Duke says so.

## Decisions Duke accepted, 2026-11-25

Recorded in bead `mjolnir-rurh.10` from Duke's reply "sounds good. dns is set. also for rtc." as accepting the advise's recommendations, and not re-opened here.

**D1.** TURN credentials go to an operator list of owner ids until TURN metering. Cost accepted: a tenant must ask to be added. `turn:relay` alone gates nobody, because every verified user holds every scope.

**D2.** Guests and the host are not TURN clients. The kernel filter covers the whole daemon uid, with no source-port-3478 exemption. Cost accepted: a guest application cannot use this server for a relay candidate, and a health probe comes from outside the host.

**D3.** Keep eturnal with a reaper. `strict_expiry` alone is insufficient. The allocation-limit spike numbers bear this out: 12 of 12 allocations on one username with the key unset, `max_allocations: 2` still allowed 4, 24 of 24 distinct usernames from one source, every lifetime request granted 600, no lifetime key, eviction only by exact `disconnect <username>`.

**D4.** The username carries expiry, class and owner only. Room and participant are in the mint log. Cost accepted: a TURN session line cannot be tied to a room without the mint log. Consequence recorded (a clarification by the author and parent, not Duke's words): mints with equal owner, class, **expiry** and signing secret are one credential, whatever the room or participant. "In one second" is not enough, because a `c1` expiry is the room token's and a rotation changes the password. Mint logs identify the **set** of mints that share a username. They never attribute one allocation to one room or participant.

**D5.** Host-wide cap 25 Mbit/s until metering.

**Until metering.** `mjolnir-rurh.4` is closed and folded as `relay-metering`, which covers the MoQ relay and has no TURN content. D1 and D5 stand until a TURN-specific meter is specified and Duke approves it.

## Decisions carried as the architect's recommendations

Not individually confirmed by Duke.

**D6.** Own unit and user, `deploy.sh --turn` only, ports as in the one screen. `3478` becomes a reserved published port. The relay range must not overlap the ephemeral range or `:published_port_range`; the check runs at deploy only.

**D7.** TURN REST, HMAC-SHA1, secret in `/var/lib/mjolnir/turn-mint/current`, at least 32 bytes from the kernel generator, mode and owner checked by the mint.

**D8.** eturnal's one peer policy applies to every credential. `c1` and `g1` are labels at the mint and in the log, not per-packet classes. Per-packet class reach needs the Pion fallback.

**D9.** The IPv6 relay address is `none`. IPv4-mapped and IPv6 peers on the IPv4 allocation we offer are refused with 443 by an address-family check before the blacklist runs. That is a refusal, not the blacklist. An IPv6 Allocate gets 440.

**D10.** Production stays off. Duke's word is the gate. The names `turn.worldtree.network` and `rtc.worldtree.network` were reported set to `45.76.77.97` on 2026-11-25 and the bead records a `dig` that day. This amendment ran no lookup.

## Parent decisions, 2026-12-02

The parent adopted the architecture review `reviews/2026-12-02-architecture-10bc095f.md` under its recorded in-scope authority. These are the parent's choices, not Duke's words. D4 is not re-opened.

**F1 = C.** An open-room mint omits TURN entirely. `c2` stays reserved. `add-open-room-kind` D5 expects `c2.<owner>.<room>.<participant>`, which D4 forbids. A compatible future contract is `<expiry>:c2.<owner>`. Issuing it needs explicit parent adoption, an amendment of D5 and the `.10.1` handoff that replaces the grammar and its test obligations together, and review. Option B (room and participant in the `c2` username) needs an explicit change to D4 and is not recommended. This ADR does not edit the other lane.

**F2.** The pre-start whole-uid filter is retained. A lab ruleset failed to start the daemon; that is not a general refutation, and no dropped tuple was identified. The control strategy is PROPOSED and unproven: a dedicated control uid that reads the cookie only, a pinned loopback endpoint, and a narrowly verified reply-direction allowance. No blanket loopback accept, no generic `ESTABLISHED` accept ahead of the drops, no source-port exception. If the daemon cannot start or be controlled it is unavailable and the filter stays. A quarantine in place of pre-start filtering needs a separately reviewed barrier design. Pion is a new daemon decision only if the control path fails.

**F3.** More than 10 allocations per canonical owner, summed across every username and class, evicts all of that owner's exact usernames. At 10, nothing. Sweeps start at most 60 s apart. The transaction takes 5 s in total. An independent watchdog stops the daemon within 5 s of a failure and detects a missed sweep within 65 s. The proposed post-expiry window is 70 s and is not measured. Bounded detection and cleanup: not a quota, not fairness, and eviction takes sibling calls that share a username.

**Cap.** The 25 Mbit/s budget covers all public egress of the daemon uid with no port exemption. The spiked rule excluded UDP source port 3478 and measured the peer direction only, so it did not show an aggregate cap. A burst of 64 KiB is proposed and a measurement gate applies.

**Gates.** The F2 feasibility run is a small pre-implementation gate. The ufw, reboot, flood, TCP and browser items are release gates after implementation.

## Parent decisions, 2026-12-02, second review

The parent adopted `reviews/2026-12-02-architecture-ebb2b2d9.md` R1–R3 as its choices, not Duke's words.

**R1.** The sweep is one snapshot, one disconnect per distinct selected username and one fresh verification within 5 s, with **zero cleanup retries**. It verifies no expired username, no session for a selected owner (a new username included) and no owner over 10. A violation fails the host closed. The second over-limit observation of one owner within one daemon activation fails closed without another cleanup. The set of such owners is bounded at 1,024, is not reset by a clean sweep, fails closed on overflow or state loss, and resets only on an explicit new activation.

**R2.** Readiness has states `BOOTSTRAPPING` (60 s, inbound closed), `READY` (the first sweep success only) and `FAILED` (latched). Each daemon start is a new activation, readiness is invalidated before start, stop and restart, and old workers never write the current file. Age is strictly `0 <= age < 65,000 ms` on `CLOCK_BOOTTIME`. The watchdog's 5 s covers scheduling and the firewall operation, kills the cgroup even if that operation fails, and keeps the egress table. Files are opened without following links and validated on the descriptor. The control uid gets a protected cookie copy, a trusted control capability that the controller never holds.

**R2a/R2b (third review).** The clock comparison is `max(0, f-1) <= u <= f+2` in whole seconds, where `f` is the floor of the BOOTTIME delta and `u` the Unix delta. It is not an absolute-difference test and not a claim to detect every step; a step that keeps `u` inside the window passes. A sweep at Unix 1000 with the wall clock at 1010 after 30 s of BOOTTIME fails. The mint applies it against the sweep start (inside the 65-second window). An independent watchdog applies it against **its own previous successful sample**, sampled at most 1 s apart, jitter included, and a failed comparison latches `FAILED` and never rebases. A fixed activation anchor was chosen and then withdrawn on the parent's later decision because ordinary NTP slew accumulated against it. A negative Unix delta always fails. Detection is limited: a step inside the window passes, slow drift is not detected, and there is no cumulative or proportional allowance. A hung watchdog is covered by an independent service-manager policy (`WatchdogSec=`, the daemon unit bound to it), documented and not observed. The sweep is a foreground oneshot through verification and publication with `TimeoutStartSec=5` and `TimeoutStartFailureMode=kill`; an independent BOOTTIME watchdog deadline armed at start plus 5 before dispatch stops the daemon within an additional 5 s without waiting for worker exit, post-stop hooks or the publication lock. Publication is fenced by deadline, activation and state. Recovery quiesces old sweep and control processes or stays unavailable. The systemd behavior is documented, not observed. The slew concern about a fixed anchor was answered by the watchdog-owned previous sample.

**R3.** See D4: equality is owner, class, **expiry** and signing secret. Mint logs identify the set of mints that share a username and never one allocation's room or participant. That is a clarification by the author and parent. D4 itself is unchanged.

**F2 probe.** The review's exact bounded probe is recorded as a specification in `spikes/f2-feasibility-probe.md`. It has not been run.

## Decisions that remain open

- The F2 feasibility result: the probe has not been run, and the architecture acceptance review is pending.
- Production enable. Duke's word.

## Consequences

- **No allocation bound but ours.** The sweep is code we own and parse text output for. A stale artefact pin breaks it. It is bounded cleanup and admits allocations between sweeps.
- **No per-owner byte count and no meter.** The owner list and the cap stand in. Both are blunt.
- **A bound on an expired credential's existing allocation** is a proposed 70 seconds after expiry, not measured. A hung sweep is caught by the watchdog at 65 s plus 5 s.
- **The kernel filter has gaps in evidence:** no ufw-active run, no reboot run, no broadcast proof, no run on the production kernel beyond a dry-run syntax check, and no demonstrated control path under the whole-uid table.
- **A later same-host WebRTC edge** needs an exception in both filters and re-opens this ADR. If eturnal's allow entry is per address, the daemon filter then stops protecting the host's public address and the kernel table is the only filter for every other UDP port on it.

### Watchdog failure budget clarification

The parent-selected watchdog-loss path has a five-second total termination
budget. WatchdogSec=2s and WatchdogSignal=SIGKILL detect loop failure without
abort/core-dump grace; the daemon is BindsTo+After the watchdog with
TimeoutStopSec=1s. Both use control-group kill, SendSIGKILL and no automatic
restart. Heartbeats attest the actual sampling/deadline loop at most 500 ms
apart. Scheduling, dependency dispatch and stop hooks cannot add time beyond
the total. Egress remains protected; recovery requires a new activation.
This replaces the earlier unspecified service-manager bound and is unmeasured.
