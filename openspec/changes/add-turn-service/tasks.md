# Tasks — add-turn-service

Amended 2026-12-01 and 2026-12-02. No product code in this pass and none is authorized. Checked items are observations already captured, worded to what was run, with the evidence file named. Unchecked items are owed. Each implementation item names the test that has to fail before the code lands. Nothing here was run on `45.76.77.97`.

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
- [x] 25 Mbit/s by `tc` HTB on a uid fwmark that **excluded** UDP sport 3478: peer direction 858.72 to 23.99 Mbit/s, Allocate and Refresh survive. A laptop netns, peer direction only. It does **not** show a 25 Mbit/s aggregate, and the contract now shapes all public egress of the uid with no port exemption (measurement gate in Gate B). Same file.
- [x] 1000 unauthenticated Allocates leave no session. Binding 28 to 44 bytes, Allocate 28 to 92. Same file.
- [x] Port range sits above the ephemeral range on morphie and, read-only, on production. `host.txt`, `verdict.md`.
- [x] **One lab ruleset failed, which is not a general refutation.** With the whole-uid table loaded in `ExecStartPre` on morphie the beam did not bind in 49 s, and `eturnalctl` said `Node is not running!`. The earlier Framework run bound after about 35 s with the table, and the same file warns that the same message appeared right after the daemon accepted an Allocate. No tuple was identified. `framework-morphie-2026-11-25.txt`, `framework-2026-11-25.txt`. This is gate 2 below.

## Decisions (Duke, 2026-11-25) — recorded, unchanged

- [x] D1 operator list of owner ids until TURN metering. See `design.md`, "Who may hold a credential".
- [x] D2 guests and the host are not clients, whole-uid filter, no source-port-3478 exemption.
- [x] D3 eturnal with a reaper, to be confirmed against the spike numbers. The numbers point to the reaper and enforce no bound themselves.
- [x] D4 username is expiry, class, owner only.
- [x] D5 25 Mbit/s host-wide cap.
- [x] The allowlist (D1) and the cap (D5) stay until a TURN-specific meter is approved. The closure of `mjolnir-rurh.4` does not remove them.
- [ ] **Not answered:** production enable on `45.76.77.97`. Duke's word is the gate. DNS is reported resolved; no pass looked it up.
- [ ] **Not individually confirmed:** unit shape, port list, REST scheme. Carried as recommendations.

## Parent decisions (2026-12-02), adopting `reviews/2026-12-02-architecture-10bc095f.md`

The parent's choices, not Duke's words. Detail in `design.md`, "Parent decisions".

- [x] F1 = C. Open-room mint omits TURN. `c2` reserved. Future A is a separate contract with its own gate (below). `add-open-room-kind` is not edited by this change.
- [x] F2. Pre-start whole-uid filter retained. Control strategy PROPOSED (control uid, pinned endpoint, reply-direction allowance). No blanket loopback accept, no generic `ESTABLISHED` accept ahead of the drops, no 3478 exemption. A daemon that cannot start or be controlled is unavailable with the filter intact.
- [x] F3. Cleanup policy adopted: more than 10 per owner summed across usernames and classes evicts every exact username of that owner; sweeps at most 60 s apart; 5 s total transaction; 5 s independent stop; stale at 65 s; proposed 70 s post-expiry window, to be measured. Not an instant quota, not fairness.
- [x] Cap covers all public egress of the daemon uid in one shared 25 Mbit/s budget, no port exemption, burst proposed at 64 KiB, measurement gate below.
- [x] Corrected: a Refresh with a removed secret returned `438 Stale Nonce` and was not retried on the new nonce. That is not a final rejection.

Second review, `reviews/2026-12-02-architecture-ebb2b2d9.md` (send-back at `ebb2b2d9`), R1–R3 adopted as the parent's choices:

- [x] R1. One snapshot, one disconnect per distinct selected username, one fresh verification snapshot, all in 5 seconds, **zero cleanup retries**. Verification: no expired username, no session for any selected owner (including under a new username), no owner over 10. A violation fails the host closed. A second over-limit observation of the same owner in one daemon activation fails closed without another cleanup. A bounded set of at most 1,024 owners, no reset by a clean sweep, overflow or state loss fails closed, reset only by an explicit new activation.
- [x] R2. States `BOOTSTRAPPING` (60 s, inbound closed), `READY` (first sweep success only), `FAILED` (latched). A per-start activation identity plus boot id. Invalidate before every start, stop and restart. Old workers never write the current file. Strict age `0 <= age < 65,000 ms` on `CLOCK_BOOTTIME`. A 5-second watchdog that includes scheduling and the firewall operation, kills the cgroup even if the firewall step fails, and keeps the egress table. Readiness invalidated on a reported failure, a hung worker caught at its 5-second deadline by the service manager. All files opened without following links, validated on the descriptor, with root-owned parents. The allowlist's 1,024 entries count duplicates before deduplication.
- [x] R2a/R2b (third review, `reviews/2026-12-02-architecture-be546944.md`). Clock comparison `max(0, f-1) <= u <= f+2` in whole seconds (not an all-discontinuity claim; example sweep 1000, BOOTTIME +30 s, wall 1010 fails), applied by the mint (current against a recent sweep start inside 65 s) and by an independent watchdog against **its own previous successful sample** (sampling at most 1 s apart, jitter included; a fixed activation anchor was withdrawn on 2026-12-02 so NTP slew does not accumulate), a failed comparison latches `FAILED` and never rebases, a negative Unix delta always fails. A foreground oneshot through verification and publication, `TimeoutStartSec=5`, `TimeoutStartFailureMode=kill`, an independent BOOTTIME watchdog deadline armed at start plus 5 before dispatch and a stop within an additional 5 s without waiting for worker exit, post-stop hooks or the publication lock. Publication fenced by deadline, activation and state. Recovery quiesces old processes or stays unavailable. The documentation contract is acceptable conditionally on F2 only. Gate A is not cleared.
- [x] R3. The control uid gets a root-provisioned protected cookie copy (a trusted control capability), not the controller. ADR 0018 states equality as equal owner, class, **expiry** and signing secret, and that logs identify a set of mints and never one allocation's room or participant.

## Gate A — before implementation acceptance (three gates)

1. - [x] **Documents reconciled** (this amendment): proposal, design, delta, tasks, ADR and steer carry F1 = C, the F3 policy and fail-closed semantics, whole-public-egress shaping, evidence-qualified F2 text, the allowlist and readiness file contracts, and "equal expiry and signing context" for equality. The production and `mjolnir-rurh.16` gates are preserved.
2. - [ ] **F2 feasibility — PENDING. The Framework laptop was offline, and nothing was run.** The exact steps are in `spikes/f2-feasibility-probe.md` (**specification, not run**). The review remains pending separately. One isolated lab experiment, then stop:
   - the exact pinned artefact, wrapper, arguments, environment, uid, cookie and run-directory permissions, and the complete ruleset;
   - capture denied tuples and process and socket state through start and one sessions-and-disconnect transaction, in both packet directions, including resolver traffic;
   - the same setup with and without the filter, compared;
   - one minimal correction at most. Do not broaden accepts iteratively until startup works;
   - show the pinned artefact starts under protection, sessions and disconnect work through the chosen control path, and that path cannot carry a relayed peer packet into a protected host or guest endpoint;
   - if a quarantine is used instead, show its barrier before release.
3. - [ ] **Fresh independent architecture review** of the amended contract and the F2 evidence. A send-back on the exact pinned contract, not conditional product acceptance. Future A does not join this gate while open TURN stays withheld.

Documentation may go to the fresh review in parallel with gate 2, with F2 marked pending. It is **not** accepted by that, and the review has to say so.

## Gate B — after implementation, before test-release acceptance or a production request (five groups)

None of these is a prerequisite to reviewing the plan.

1. - [ ] **Offline tests:** the sweep's single-transaction and zero-retry behavior, verification including a new username for an evicted owner, the second-observation and set-bound rules (overflow, state loss, no reset by clean sweeps), the readiness state machine (bootstrap, latched failure, activation change, late worker, overdue worker, a worker hung holding the publication lock, quiescence before recovery, strict age), the clock comparison (the 1000/1010 with 30 s example failing at the watchdog's next sample even after a sweep rebase, bounds at the quantization edges, negative Unix delta, 500 ppm slew over hours not failing, the watchdog sample not writable or rebased by a sweep, a hung watchdog stopping the daemon via the bound unit), file validation (symlinks, descriptor checks, parents, bounds, duplicate counting before deduplication), the watchdog's deadline including a failed firewall step; mint, owner derivation, allowlist and readiness-file validation, equality and collision cases (equal expiry and signing secret), optional-room fault behavior, exact-username collateral eviction, multi-class owner totals, malformed, truncated and oversized listings, deadlines, stale readiness, restart and failure ordering, secret rotation. Include a Refresh with a removed secret retried on the new nonce.
2. - [ ] **Production-like Ubuntu host lab:** pinned binary, listeners, cookie and sandbox, resource ceilings; IPv6 and TCP relay refusals; every denied address class including broadcast and `192.0.0.0/24` and `198.18.0.0/15`; live guest on a TAP and same-host targets; a positive public-peer control. Repeat with the daemon blacklist removed and the relay range at the default so kernel independence is exercised. The `RestrictAddressFamilies` spike.
3. - [ ] **Lifecycle on that host with ufw active:** start, restart, reboot, ufw reload, failed install, reload and remove, sweep failure and concurrent allocations, with no unprotected reachability window. Not required on production.
4. - [ ] **Measurements** with thresholds recorded before measuring: the aggregate cap in both directions under load with the bounded burst and control progress; CPU, memory, task, conntrack and packet-rate pressure under authenticated and unauthenticated floods; the observed worst-case sweep time and the 70-second window; the Refresh lifetime grant. A failed budget refuses release.
5. - [ ] **TCP 3478 relay transport and the browser journey:** `iceTransportPolicy: relay` from another network on a test install, then an independent product review. Production enable still needs Duke's explicit authorization. A same-host edge journey belongs to `mjolnir-rurh.16`.

## Future A — `mjolnir-rurh.10.1`, its own finite pre-issuance gate

- [ ] Explicit recorded parent adoption of `<expiry>:c2.<owner>`.
- [ ] Amend `add-open-room-kind` D5 (`design.md:55`, `tasks.md:56` and `:69`) and the `.10.1` description, replacing the grammar and its test obligations together. Preserve every non-TURN full-root requirement. Not done here.
- [ ] Review, and tests for cross-kind inequality (equal owner and expiry, each credential verified against its full username) and same-class equality (equal owner, class, expiry and secret, for both call classes). Until then open rooms get no TURN credential.

## Implementation (after gate A and an independent accept)

- [ ] Mint module. First test, not in tree: `test/mjolnir/turn/mint_test.exs`. Fails until `lib/mjolnir/turn/mint.ex` exists.
- [ ] Owner list and readiness read on every mint, per the file contracts in `design.md`. First test, not in tree: in `test/mjolnir/api/turn_credentials_test.exs`.
- [ ] Routes and scope `turn:relay`. First test, not in tree: `test/mjolnir/api/turn_credentials_test.exs` plus the room-mint assertions. Fails until the router and `auth.ex` change.
- [ ] Pure rule builder for the egress table (whole uid, no source-port clause, written ranges, all IPv6, none of the forbidden accepts) and the overlap refusal. First test, not in tree: `test/mjolnir/turn/rules_test.exs`.
- [ ] `deploy.sh --turn`: hash-verified tarball, unit, user and home, control uid, `/etc/mjolnir-turn/`, the egress table before the daemon, the sweep service and timer, the watchdog, inbound rules after one successful sweep and removed first on stop, a failed enable opens nothing, no restart of `mjolnir`. Output recorded on a test host, not production.
- [ ] Sweep service. First test: over recorded `eturnalctl sessions` output, per `design.md`. The live eviction is a lab observation.
- [ ] Watchdog. First test: stale, missing and invalid readiness each lead to inbound removal then daemon stop, and the table survives.
- [ ] `scripts/turn-mint-secret.sh`: overlap of the larger of 3600 and `:relay_token_max_ttl`, plus 60 seconds, emergency replacement, YAML byte-identical outside the secret list.
- [ ] Add `3478` to `:published_port_reserved`. First test: extend `test/mjolnir/published_ports_test.exs`.
- [ ] Rate cap on all public egress of the uid, installed and removed by the same flag.
- [ ] Runbook `docs/runbooks/turn-service.md` and fold only after an independent accept and the gates above.
- [ ] A later node, not this change: a TURN-specific meter. Until it is specified and Duke approves it, the allowlist and the cap stay.
