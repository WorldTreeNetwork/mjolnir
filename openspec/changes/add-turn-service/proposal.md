# add-turn-service

> **AMENDED 2026-12-01 and 2026-12-02, NOT ACCEPTED.** Node `mjolnir-rurh.10` (turn-service). Duke put TURN in scope on 2026-11-25 and, the same day, accepted five recommendations (owner allowlist, whole-uid egress filter with no source-port exemption, eturnal with a reaper, owner-only username, 25 Mbit/s cap). This amendment records them and repairs the send-back advise. On 2026-12-02 the parent adopted the independent architecture review `23fe56bd`: open-room TURN withheld (F1 = C), the pre-start filter retained with a PROPOSED and unproven control path (F2), a bounded cleanup policy (F3), and a cap over all public egress of the uid. The F2 feasibility run is pending (Framework offline). A fresh independent review is owed. Production enable is unanswered. Open-room TURN credentials are held (`mjolnir-rurh.10.1`). No product code until an independent accept. Record: [`steer.md`](steer.md).

This change is node A (`turn-service`) and node B (`turn-credentials`) from `docs/plans/webrtc-turn-sfu.md`.

## Why

A WebRTC client that cannot reach another peer needs a TURN server it can name as an ICE server. Mjolnir does not have one. A TURN server on this host is also a proxy that sends from the host itself, so a relayed packet to `10.200.0.1`, a guest address, or loopback walks past the inbound firewall. The service has to exist, and it has to be unable to make that walk.

## What

- Host service `mjolnir-turn`, process eturnal 1.12.3 (Apache-2.0, the official glibc tarball, hash-pinned), own systemd unit and unprivileged user. UDP and TCP 3478 for STUN/TURN. Relay allocations on UDP `61000–65535`. RFC 6062 TCP relaying is not implemented by this eturnal and stays off. TLS on 5349 stays off. TCP 443 stays the gateway's.
- Off by default (`:turn_enabled`, `:turn_host`). Installed, changed, or removed only by `deploy.sh --turn`. That flag does not restart the controller, the gateway, or `mjolnir-relay`.
- Credentials are the TURN REST ephemeral scheme. The controller holds the shared secret. Username is `<unix-expiry>:<class>.<owner id>` and nothing more: no room, participant or label. Room and participant go in the mint log. Classes: `c1` protected-room call, `g1` general, `c2` reserved and not minted. Only owners on an operator list get a credential. The room mint response gains `ice_servers` for a listed owner on a protected room when TURN is configured. `POST /api/turn/credentials` serves a general credential behind scope `turn:relay` and the list. Owner comes from `Mjolnir.Deploy.Owner.mint_owner/1` on the verified `sub`.
- Two egress filters, both required. eturnal `blacklist_peers`, and a netfilter table of its own that drops everything the daemon uid sends to the written ranges, local, broadcast and multicast addresses and all IPv6, with no source-port exemption. The table is installed before the daemon starts. A control path that lets the daemon bind and answer a control caller while it is loaded is **proposed and unproven** (F2). A sweep evicts expired sessions and owners above 10 allocations (summed across usernames and classes), and a watchdog stops the daemon if a sweep fails, because eturnal enforces neither bound. A host-wide 25 Mbit/s cap on all public egress of that uid is installed with the same flag.
- Secret file `/var/lib/mjolnir/turn-mint/current` mode `0600` root. `scripts/turn-mint-secret.sh` overlaps the old and new secrets. The daemon is told both.

**Rigor:** architecture (security). **Blast:** new public UDP and TCP listener, a shared secret on the host, a way to proxy packets from the host if either filter is wrong.

Design: [`design.md`](design.md). Draft ADR: [`docs/decisions/0018-turn-service.md`](../../../docs/decisions/0018-turn-service.md). Spikes: [`spikes/verdict.md`](spikes/verdict.md). Review: [`reviews/2026-11-25-advise.md`](reviews/2026-11-25-advise.md).

## Impact

- Capabilities: ADDED `turn-service` (daemon, filters, credentials, list, reaper, mint).
- ADRs: draft `docs/decisions/0018-turn-service.md`.
- Code, after accept: `lib/mjolnir/turn/` (mint, owner list), route and scope in the API, `systemd/mjolnir-turn.service`, the sweep and watchdog, `scripts/deploy.sh` (`--turn`), `scripts/turn-mint-secret.sh`, config keys. No change to `native/mjolnir_gateway` or `native/mjolnir_relay`.
- Host: system user `mjolnir-turn`, `/etc/mjolnir-turn/` root-owned, firewall openings for 3478 and the relay range, the egress table, a rate cap, a sweep timer and a watchdog.
- Not changed: guest images, the gateway's TCP 443, the relay's UDP 443. `mjolnir-rurh.4` is closed and folded as `relay-metering`, which governs the MoQ relay only. It does not meter TURN and does not retire the owner list or the cap.

## User journey & surfaces

No new UI because this change ships the service and the credential API. A browser client is a later node.

- Operator enables TURN, sets the public name, deploys with `./scripts/deploy.sh <host> --turn`.
- `systemctl status mjolnir-turn` is active. A signed-in user on the operator list with `turn:relay` receives `ice_servers` from `POST /api/turn/credentials`. A room mint for a protected room by a listed owner includes the same shape. An unlisted owner and an open room get no `ice_servers` and an otherwise unchanged response.
- Off: the unit is absent, 3478 is closed, and no table, rule or timer named `mjolnir-turn` remains.
- Failed: with no secret file, or with the egress table not installable, the unit does not start and no inbound rule exists.
- Acceptance of the service itself: a real TURN client allocates, and a relay toward `10.200.0.1` is refused by the daemon and, with the daemon filter emptied and ufw active, dropped by the kernel table with an empty capture on the target interface. A browser on another network on relay-only ICE completing a call through a test install is owed before any production question.

## Preparation

- Inputs: `docs/plans/webrtc-turn-sfu.md` node A and node B. Spikes S1 and S2 on morphie, 2026-11-26, and the advise-round and Framework spikes of 2026-11-25. Precedent: `edge-relay`, `relay-room-auth`, ADR 0016.
- Outcome: this amended contract. Product code waits for a fresh advise.

## Out of scope

- TURN over TLS on TCP 443 through the gateway (`turn-tls-443` in the plan).
- TLS on 5349.
- The WebRTC gateway / SFU, WHIP, WHEP, and the browser page.
- **A TURN meter**: per-owner byte caps and billing. None exists or is approved. Session byte lines are a scrape point only. The owner list and the 25 Mbit/s cap stand until one is approved.
- Open-room TURN credentials and the `c2` mapping (`mjolnir-rurh.10.1`). Held.
- IPv6 relay allocations. The daemon may bind no IPv6 relay address.
- Hairpin of a relayed packet into a guest's published UDP port (plan spike S10).
- DNS for `turn.worldtree.network`. Duke reports it set (2026-11-25, with `rtc.worldtree.network`), both aimed at `45.76.77.97`. This amendment did not look it up.
- Production enable on `45.76.77.97`. Unanswered. Duke's word is the gate.
