# Tasks — add-turn-service

Amended 2026-12-01. No product code in this pass and none is authorized. Checked items are observations already captured, worded to what was run, with the evidence file named. Unchecked items are owed. Each implementation item names the test that has to fail before the code lands. Nothing here was run on `45.76.77.97`.

## Observed (spikes, 2026-11-25 and 2026-11-26)

Evidence under `spikes/evidence/`. Lab hosts: morphie (Arch), the Framework laptop (netns), neither is production.

- [x] eturnal 1.12.3 (container) accepts the username shape, a second secret, and refuses an expired Allocate and an expired Refresh. `s1-allocate.txt`, `s1-second-secret.txt`, `s1-expiry.txt`, `s1-already-expired.txt`, `s1-eturnal.log`. The username shape tested included `.room.participant`; the amended shape (owner only) is shorter and was **not** re-run. [owed below]
- [x] Seven IPv4 peers got 403 with `recommended` (`10.200.0.1`, `127.0.0.1`, `169.254.1.1`, `10.1.2.3`, `192.168.0.164`, `100.64.1.1`, `224.0.0.1`). `s1-blacklist.txt`.
- [x] With the glibc tarball: `172.16.9.9`, `240.0.1.1`, `0.1.2.3` and an explicit non-`recommended` entry (`1.1.1.1`) refused with 403; `9.9.9.9` allowed. `advise-2026-11-25.txt` spike 6.
- [x] REQUESTED-TRANSPORT TCP returns 442. CONNECT returns 405. TCP 3478 accepted raw STUN and did not accept an RFC 4571 length prefix. `s1-tcp-transport.txt`, `advise-2026-11-25.txt` spike 6. A browser over TCP 3478 was **not** run.
- [x] IPv4-mapped and IPv6 peers on an IPv4 allocation return 443, not 403. `s1b-mapped.txt`.
- [x] An IPv6 relay request returns 440 and the beam holds no IPv6 socket. `advise-2026-11-25.txt` spike 4.
- [x] A live allocation still sends after the username timestamp. `s1c-send.txt`, `s1c-sessions.txt`.
- [x] No allocation bound is enforced, no lifetime ceiling exists, every lifetime request is granted 600 on Allocate, `disconnect <username>` evicts. `advise-2026-11-25.txt` spike 1. The Refresh grant was not tabulated.
- [x] Reload keeps a live allocation. Removed secret refuses a new Allocate. Malformed YAML on reload keeps the listener, on start does not listen. `advise-2026-11-25.txt` spike 2.
- [x] The tarball: no packet to a third party at start, listeners `0.0.0.0:3478` and `127.0.0.1:3470`, `modules: {}` adds none. `advise-2026-11-25.txt` spike 5. On morphie, not production.
- [x] With a rule that matched the uid and **no source port**, the uid drops 10/8, 127/8, 169.254/16, 192.168/16 and 100.64/10 and 224/4, with empty captures on `dummy-mjolnir` and `lo` and a public packet on `eno1`. `s2-counters.txt`, `s2-tcpdump-*.txt`. This is **not** evidence for a port-keyed rule, which was never run, and the contract no longer uses one.
- [x] Whole-uid `inet mjolnir_turn` table in a netns: fib local, multicast and the prefix rules drop the relayed datagram (+5 each, listener 0) after a positive control. Broadcast not proven, ufw not run, reboot not run. `framework-morphie-2026-11-25.txt`.
- [x] `nft -c` accepts `meta skuid` on production's kernel (6.8.0-151-generic, nftables 1.0.9). Dry run, tables unchanged. Same file.
- [x] 25 Mbit/s by `tc` HTB on a uid fwmark excluding UDP sport 3478: 858.72 to 23.99 Mbit/s, Allocate and Refresh survive. On a laptop netns. Same file.
- [x] 1000 unauthenticated Allocates leave no session. Binding 28 to 44 bytes, Allocate 28 to 92. Same file.
- [x] Port range sits above the ephemeral range on morphie and, read-only, on production. `host.txt`, `verdict.md`.
- [ ] **Refuted, not a task:** installing the whole-uid table before the process starts. The beam did not bind and `eturnalctl` reported the node down. `framework-morphie-2026-11-25.txt`. This is open item R-1 below.

## Decisions (Duke, 2026-11-25) — recorded

- [x] D1 operator list of owner ids until TURN metering. See `design.md`, "Who may hold a credential".
- [x] D2 guests and the host are not clients, whole-uid filter, no source-port-3478 exemption.
- [x] D3 eturnal with a reaper, to be confirmed against the spike numbers. The numbers are in `design.md`; they point to the reaper and do not enforce a bound themselves.
- [x] D4 username is expiry, class, owner only.
- [x] D5 25 Mbit/s host-wide cap.
- [x] The allowlist (D1) and the cap (D5) stay until a TURN-specific meter is approved. The closure of `mjolnir-rurh.4` does not remove them.
- [ ] **Not answered:** production enable on `45.76.77.97`. Recommended: no, until a fresh advise accepts this amended contract and a browser on another network has relayed through a test install. Duke's word is the gate. DNS is reported resolved; this pass did not look it up.
- [ ] **Not individually confirmed:** unit shape, port list, REST scheme. Carried as recommendations.

## Open before accept (can change the design; no product code before these)

- [ ] **R-1 (fork F2).** Find how the daemon binds and how `eturnalctl` and the reaper reach it while the whole-uid table is loaded. Evidence to produce: the daemon listens with the table present at start; the lifecycle invariant holds at start, restart and reboot; the reaper can list and disconnect. Candidates are in `steer.md`.
- [ ] **F3.** Decide the per-owner allocation number, the reaper cadence and what happens at the bound. `disconnect` evicts a whole username only.
- [ ] **F1.** Decide the open-room TURN mapping (`mjolnir-rurh.10.1`). Until then open rooms get no TURN credential. See `design.md`, "Open-room TURN identity".
- [ ] Spike on the production host or an identical Ubuntu 24.04 install: the final kernel filter with ufw active, repeatable script beside `scripts/test-relay-stop.sh`, daemon blacklist emptied, relay range at eturnal's default. Targets: `127.0.0.1`, the host's public address, `10.200.0.1`, `10.255.255.1`, a live guest on a TAP, `224.0.0.251`, `169.254.169.254`, broadcast. Every capture empty, a public peer still receives, and after a reboot.
- [ ] Spike: the tarball on that host: listeners, cookie owner and mode, no packet to a third party at start.
- [ ] Spike: the 25 Mbit/s cap on that host's kernel with ufw, and its removal.
- [ ] Spike: the Refresh lifetime grant, and memory under an unauthenticated flood on 3478.
- [ ] Spike: `RestrictAddressFamilies` without `AF_INET6`.
- [ ] Spike: usernames of the amended shape (`<unix>:c1.<owner>`, `<unix>:g1.<owner>`) allocate, refuse when expired, and are readable by the reaper's parser.
- [ ] Probes for `192.0.0.0/24` and `198.18.0.0/15` against the daemon filter.
- [ ] A client over TCP 3478 through the relay transport.
- [ ] Journey: a browser on another network, `iceTransportPolicy: relay`, completes a call through a test install while attempts toward `10.200.0.1`, loopback, a mapped form and a guest address are refused and counted. Test install only.
- [ ] Fresh advise on the amended contract (Astra), after the items above. This replaces the 2026-11-25 send-back.

## Implementation (after a fresh advise accepts)

- [ ] Mint module. First test, not in tree: `test/mjolnir/turn/mint_test.exs` (owner from `sub`, forged owner ignored, HMAC, expiry, `c1` and `g1` owner-only, `c2` never produced, same-class same-second byte-equal, secret absent or wrong mode). Fails until `lib/mjolnir/turn/mint.ex` exists.
- [ ] Owner list read on every mint. First test, not in tree: in `test/mjolnir/api/turn_credentials_test.exs` (list absent is nobody, unlisted owner 403 on the route and no `ice_servers` on the room mint).
- [ ] Routes and scope `turn:relay`. First test, not in tree: `test/mjolnir/api/turn_credentials_test.exs` plus the room-mint assertions: `ice_servers` for a listed owner on a protected room; absent for an open room, an unlisted owner, and each TURN fault, with the rest of the response unchanged. Fails until the router and `auth.ex` change.
- [ ] Pure rule builder for the egress table (whole uid, no source-port clause, written ranges, all IPv6) and the overlap refusal. First test, not in tree: `test/mjolnir/turn/rules_test.exs`. The kernel observations stay lab scripts.
- [ ] `deploy.sh --turn`: hash-verified tarball, unit, user and home, `/etc/mjolnir-turn/`, the egress table, inbound rules after the unit is active and removed when it stops, a failed enable opens nothing, no restart of `mjolnir`. The command output is recorded on a test host, not production.
- [ ] Reaper timer and script. First test: over recorded `eturnalctl sessions` output (expiry, owner bound, an unparseable line). The live eviction is a lab observation.
- [ ] `scripts/turn-mint-secret.sh`: overlap of the larger of 3600 and `:relay_token_max_ttl`, plus 60 seconds, emergency replacement, YAML byte-identical outside the secret list. The reload-with-live-allocation observation already exists; the script's own run on a lab host is the check.
- [ ] Add `3478` to `:published_port_reserved`. First test: extend `test/mjolnir/published_ports_test.exs`.
- [ ] Rate cap install and remove by the same flag, observed on the test host (present with the unit, gone after removal, measured under 25 Mbit/s).
- [ ] Runbook `docs/runbooks/turn-service.md` and fold only after a fresh advise and the items above.
- [ ] A later node, not this change: a TURN-specific meter. Until it is specified and Duke approves it, the allowlist and the cap stay.
