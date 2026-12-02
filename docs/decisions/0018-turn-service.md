# ADR 0018 — TURN service

**Status:** Draft, amended 2026-12-01. **Not accepted.** Duke accepted five recommendations on 2026-11-25 (D1–D5 below). The rest is the architect's text and the send-back repair. A fresh advise (Astra) over `openspec/changes/add-turn-service/` is owed before any implementation. Production enable is unanswered.
**Change:** [`add-turn-service`](../../openspec/changes/add-turn-service/proposal.md)
**Spikes:** [`verdict`](../../openspec/changes/add-turn-service/spikes/verdict.md)
**Review:** [`2026-11-25-advise`](../../openspec/changes/add-turn-service/reviews/2026-11-25-advise.md) (send-back), [`steer`](../../openspec/changes/add-turn-service/steer.md)
**Plan:** [`webrtc-turn-sfu.md`](../plans/webrtc-turn-sfu.md) nodes A and B. Where the plan and this ADR disagree, this ADR and the change win; the plan marks its superseded lines.

## One screen

1. `mjolnir-turn` is eturnal 1.12.3, the official glibc tarball, hash-pinned, its own user and unit. Not the gateway, not the relay, not a guest.
2. Off until `:turn_enabled` and `:turn_host` are set. `deploy.sh --turn` is the only install and remove path.
3. UDP and TCP 3478. Relay UDP 61000–65535, above the kernel ephemeral range 32768–60999. No 5349. No TCP 443. No IPv6. No TCP relaying.
4. The controller mints TURN REST credentials. The username is `<expiry>:<class>.<owner>` and no more. Only owners on an **operator list** get one. Room mint grows `ice_servers` for a listed owner on a protected room. General use is `POST /api/turn/credentials`, scope `turn:relay`, and the list.
5. Two egress filters. The daemon's peer blacklist, and a netfilter table of its own that drops everything the daemon's **whole uid** sends to local, broadcast, multicast and the written private ranges, and all IPv6, with **no source-port-3478 exemption**. A host-wide **25 Mbit/s** cap and a **reaper** ride the same flag.
6. The shared secret is root-only and is not the relay signing key. Rotation overlaps two secrets for the longest credential life plus 60 s. A live allocation survives the reload (observed).
7. eturnal enforces no allocation bound and offers no lifetime ceiling (observed). `strict_expiry` stops Refresh and a new Allocate. The reaper is the bound.
8. Open-room TURN credentials are held (`c2` is reserved, not minted).
9. Do not enable on production until a fresh advise accepts this text, a browser on another network has relayed through a test install, and Duke says so.

## Decisions Duke accepted, 2026-11-25

Recorded in bead `mjolnir-rurh.10` from Duke's reply "sounds good. dns is set. also for rtc." as accepting the advise's recommendations, and not re-opened here.

**D1.** TURN credentials go to an operator list of owner ids until TURN metering. Cost accepted: a tenant must ask to be added. `turn:relay` alone gates nobody, because every verified user holds every scope.

**D2.** Guests and the host are not TURN clients. The kernel filter covers the whole daemon uid, with no source-port-3478 exemption. Cost accepted: a guest application cannot use this server for a relay candidate, and a health probe comes from outside the host.

**D3.** Keep eturnal with a reaper. `strict_expiry` alone is insufficient. The allocation-limit spike numbers bear this out: 12 of 12 allocations on one username with the key unset, `max_allocations: 2` still allowed 4, 24 of 24 distinct usernames from one source, every lifetime request granted 600, no lifetime key, eviction only by exact `disconnect <username>`.

**D4.** The username carries expiry, class and owner only. Room and participant are in the mint log. Cost accepted: a TURN session line cannot be tied to a room without the mint log. Consequence recorded: two same-class mints by one owner in one second are one credential.

**D5.** Host-wide cap 25 Mbit/s until metering.

**Until metering.** `mjolnir-rurh.4` is closed and folded as `relay-metering`, which covers the MoQ relay and has no TURN content. D1 and D5 stand until a TURN-specific meter is specified and Duke approves it.

## Decisions carried as the architect's recommendations

Not individually confirmed by Duke.

**D6.** Own unit and user, `deploy.sh --turn` only, ports as in the one screen. `3478` becomes a reserved published port. The relay range must not overlap the ephemeral range or `:published_port_range`; the check runs at deploy only.

**D7.** TURN REST, HMAC-SHA1, secret in `/var/lib/mjolnir/turn-mint/current`, at least 32 bytes from the kernel generator, mode and owner checked by the mint.

**D8.** eturnal's one peer policy applies to every credential. `c1` and `g1` are labels at the mint and in the log, not per-packet classes. Per-packet class reach needs the Pion fallback.

**D9.** The IPv6 relay address is `none`. IPv4-mapped and IPv6 peers on the IPv4 allocation we offer are refused with 443 by an address-family check before the blacklist runs. That is a refusal, not the blacklist. An IPv6 Allocate gets 440.

**D10.** Production stays off. Duke's word is the gate. The names `turn.worldtree.network` and `rtc.worldtree.network` were reported set to `45.76.77.97` on 2026-11-25 and the bead records a `dig` that day. This amendment ran no lookup.

## Decisions that are open

These are forks for the orchestrator and Duke. The ADR does not decide them.

**F1.** Open-room TURN identity (`mjolnir-rurh.10.1`). `add-open-room-kind` D5 expects `c2.<owner>.<room>.<participant>`. D4 forbids room and participant in the username. They cannot both stand. Smallest proposed separate version: `c2` as a class letter only, `<unix>:c2.<owner>`, with cross-kind inequality as the only separation and the root in the mint log. Not accepted. Until a decision, an open room gets no TURN credential and no `c1`.

**F2.** How the daemon binds, and how `eturnal` operator calls and the reaper reach it, while the whole-uid egress table is loaded. The lab refuted loading the table before the process. The lifecycle invariant (no daemon without the table) stays as the requirement.

**F3.** The reaper's per-owner allocation number, cadence, and action at the bound. `disconnect` evicts a whole username only.

## Consequences

- **No allocation bound but ours.** The reaper is code we own and parse text output for. A stale artefact pin breaks it.
- **No per-owner byte count and no meter.** The owner list and the cap stand in. Both are blunt.
- **A bound on an expired credential's existing allocation** is credential life plus about a reaper interval. Without the reaper it is the granted lifetime, observed 600 s on Allocate.
- **The kernel filter has gaps in evidence:** no ufw-active run, no reboot run, no broadcast proof, no run on the production kernel beyond a dry-run syntax check.
- **A later same-host WebRTC edge** needs an exception in both filters and re-opens this ADR. If eturnal's allow entry is per address, the daemon filter then stops protecting the host's public address and the kernel table is the only filter for every other UDP port on it.
