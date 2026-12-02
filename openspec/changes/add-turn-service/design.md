# add-turn-service — design

Nodes A and B of `docs/plans/webrtc-turn-sfu.md`. Spikes: [`spikes/verdict.md`](spikes/verdict.md). Reviews: [`reviews/2026-11-25-advise.md`](reviews/2026-11-25-advise.md) (send-back), its [blind take](reviews/2026-11-25-advise-blind.md), and [`reviews/2026-12-02-architecture-10bc095f.md`](reviews/2026-12-02-architecture-10bc095f.md) (send-back on F1–F3). Orchestrator record: [`steer.md`](steer.md).

> **AMENDED 2026-12-01, again 2026-12-02.** This text replaces the 2026-11-25 draft. It records Duke's five decisions of 2026-11-25 exactly, repairs the send-back, and records the parent's choices of 2026-12-02 on F1–F3 and the cap after the independent architecture review `23fe56bd`. Every statement carries a source tag. Where no source exists the statement is **OPEN** and nothing is built on it. This contract is **not accepted**. Documentation is ready for a fresh independent architecture review **except** the F2 control path, which is proposed and pending an isolated feasibility run (the Framework laptop was offline). Production enable is unanswered. No product code exists or is authorized by this text.

Source tags used below:

- **[D]** Duke, 2026-11-25, "sounds good. dns is set. also for rtc." recorded as accepting the five recommendations of the advise (bead `mjolnir-rurh.10`).
- **[R]** a required change of the send-back advise (`reviews/2026-11-25-advise.md`), applied as written.
- **[S]** a spike observation, with the evidence file named.
- **[A]** proposed by this amendment to make a rule testable. Not decided by Duke. The fresh advise looks at each.
- **[P]** a parent decision of 2026-12-02 adopting the architecture review `reviews/2026-12-02-architecture-10bc095f.md`. A choice of the parent, not Duke's words.
- **[OPEN]** no source. Listed in `tasks.md` as an owed gate or spike.

## Decisions recorded (Duke, 2026-11-25)

| # | Decision | Where it lands |
|---|---|---|
| D1 | TURN credentials go to an **operator list of owner ids** until appropriate TURN metering exists. | Credential, "Who may hold a credential" |
| D2 | **Guests and the host are not TURN clients.** The kernel filter covers the whole daemon uid. **No source-port-3478 exemption.** | Egress filter |
| D3 | **eturnal with a reaper.** `strict_expiry` alone is insufficient. To be confirmed against the allocation-limit spike numbers. | Reaper, below. The numbers are in the table there |
| D4 | The username carries **expiry, class and owner only**. Room and participant go in the mint log. | Credential |
| D5 | **Host-wide cap 25 Mbit/s** until metering. | Rate cap |

Not answered, and not decided here: production enable on `45.76.77.97`. Also not individually confirmed by Duke: the unit shape, the port list and the REST scheme (advise decision 6). They stay the architect's recommendations (eturnal subject to D3).

## Parent decisions, 2026-12-02 [P]

The parent adopted the independent architecture review [`reviews/2026-12-02-architecture-10bc095f.md`](reviews/2026-12-02-architecture-10bc095f.md) (Astra, at `10bc095f`, send-back on F1–F3) as its choice under its recorded in-scope authority. These are the parent's choices and not Duke's words. D1–D5 and Duke's quoted reply are unchanged. D4 is not re-opened. Nothing here clears an acceptance marker or authorizes a deploy.

| # | Parent decision | Where |
|---|---|---|
| F1 | **C.** An open-room mint omits TURN entirely. `c2` stays reserved. A (`<expiry>:c2.<owner>`) is a compatible future contract with its own pre-issuance gate. | Open-room section |
| F2 | The pre-start whole-uid filter is **retained**. The control strategy (control uid, pinned endpoint, reply-direction allowance) is **PROPOSED** and needs an isolated feasibility run. No blanket loopback accept, no generic `ESTABLISHED` accept ahead of the drops, no 3478 exemption. A daemon that cannot start or be controlled is unavailable with the filter intact. | Egress filter |
| F3 | Cleanup policy: more than 10 allocations per owner, summed across usernames and classes, evicts all that owner's usernames. Sweeps start at most 60 s apart, a 5 s total transaction, a 5 s independent stop, stale at 65 s, a proposed 70 s post-expiry window. Not an instant quota and not fairness. | Reaper |
| Cap | All public egress of the daemon uid in one shared 25 Mbit/s budget, no port exemption, a proposed burst, and a measurement gate. | Rate cap |
| Gates | F2 feasibility is a small pre-implementation gate, separate from the release gates. | `tasks.md` |
| Files | The allowlist and readiness contracts are the author's routine choices, tagged [A]. | Reaper |

### What "until metering" means

`mjolnir-rurh.4` (relay-limits-metering) is closed and folded as `openspec/specs/relay-metering/spec.md`. That spec governs the MoQ relay and has no TURN content (checked 2026-12-01: no whole-word `turn`, `TURN` or `eturnal` occurs in it; the substring only appears inside words such as "return"). The orchestrator's rule, 2026-12-01: closing `.4` does not remove the owner allowlist (D1) or the 25 Mbit/s cap (D5). **Both stay until a TURN-specific meter is specified and Duke approves it.** The 2026-11-25 plan text that says per-owner TURN caps "arrive with `mjolnir-rurh.4`" is stale and is marked so in the plan.

## What changed from the 2026-11-25 draft, and why

| Draft said | Now | Source |
|---|---|---|
| username `<unix>:<class>.<owner>[.<room>.<participant>]`, `g1` with an optional label | `<unix>:<class>.<owner>` only | [D] D4 |
| scope `turn:relay` is the gate | scope **and** the owner allowlist. The scope alone gates nobody: every verified user JWT holds every scope (`lib/mjolnir/api/auth.ex:51`, `:250`, advise B3) | [D] D1, [R] |
| kernel filter matches uid **and** source port 61000–65535 | whole uid, every protocol, no relay-port reference, no 3478 exemption | [D] D2, [R] B2 |
| rules added after the unit is active | the table is installed before the daemon starts and exists whenever it does; the control path is PROPOSED and awaits an isolated feasibility run | [R] B1, [P] F2, [S] |
| cap 100 Mbit/s | 25 Mbit/s | [D] D5 |
| "`strict_expiry` ends refresh", reaper absent | reaper required | [D] D3, [S] |
| rotation overlap 600 + 60 s | longest credential life + 60 s, plus an emergency replacement | [R] B4 |
| `ice_servers` "when TURN is configured" | defined: a file read on every mint, any fault omits the field | [R] B5 |
| IPv6 off in prose only | in the spec, with a refusal scenario | [R] B6 |
| eturnal "1.12.x", image or tarball, `STUN_SERVICE=false` | one artefact, version and hash | [R] M2, [S] |
| DNS "no A record" | reported resolved by Duke and in the bead; **not re-verified here** | [D], bead note |
| seven open ASKs | answered (D1–D5), or listed as OPEN | [D] |

## The server

eturnal **1.12.3**, the official glibc tarball `eturnal-1.12.3-linux-glibc-x64.tar.gz`, SHA-256 `4a16e00592802777163efbfaf3c05efc1ab9e61d85b6f16cac8921e234425c8c` [S `spikes/evidence/advise-2026-11-25.txt`]. Production has no Docker, so the container wrapper is not part of this change. The deploy verifies that hash before installing. Not coturn. A Pion daemon stays the fallback if the fresh advise rejects the reaper (D3 option 3 of the advise) [D].

Observed on the tarball, on morphie (an Arch laptop, not production) [S]:

- Listens UDP and TCP `0.0.0.0:3478` and TCP `127.0.0.1:3470` (Erlang distribution, `-start_epmd false`). The host's own `epmd` on 4369 is a different process.
- `modules: {}` opened no listener. At start, a capture of UDP 3478 excluding the host recorded 0 packets, and the log has no `stun.conversations.im` line. The `STUN_SERVICE=false` variable belongs to the container wrapper and is not needed for the tarball. The requirement is the behaviour (no packet to a third party), not the variable [R] M2.
- The service user needs a home for `.erlang.cookie` (observed: mode 400, owner the service user, 33 bytes) and a writable `run/` and `log/` under the prefix. Without `run/`, eturnal aborts before bind.

Not yet seen **on the production host**: the tarball running, its cookie file, its listeners, the start capture. **[OPEN]** owed spike, in `tasks.md`.

## Unit, ports, inbound

Unit `mjolnir-turn`, user `mjolnir-turn`, `/etc/mjolnir-turn/` root-owned, off unless `:turn_enabled` and `:turn_host`, changed only by `deploy.sh --turn` [recommendation, carried]. Ports: UDP and TCP 3478, relay UDP `61000–65535`, no 5349, no TCP 443. `ip_local_port_range` is `32768–60999` on morphie and, read-only, on `45.76.77.97` [S `verdict.md`, host table]. `3478` joins `:published_port_reserved`; `--turn` refuses an overlap with `:published_port_range` or `ip_local_port_range`. The overlap is checked at deploy only [R] L4, so a later change to either range is not caught. That is a limit, not a promise.

Inbound openings [R] M3, one rule each, added after the unit is active and removed when it stops: UDP 3478, TCP 3478, UDP `61000–65535`, on the public interface. A failed enable opens none of them.

Sandbox [R] M8: empty capability set (3478 is above 1024), `NoNewPrivileges`, `ProtectSystem=strict`, `PrivateTmp`, `ProtectHome`, `PrivateDevices`, memory, task and CPU limits, `RestrictAddressFamilies` limited to what the daemon needs. The service home lives under `/var/lib`, not `/home`, so `ProtectHome` and the cookie coexist. **[OPEN]** the memory, task and CPU numbers, and the minimal address-family list, come from measurement in the implementation. The advise gave none.

## Egress filter

**D2:** the daemon's uid is not a client of itself. Guests and the host never use this server. So the filter does not look at the source port at all.

The kernel filter [D] D2, [R] B2:

- applies to every packet owned by `mjolnir-turn`, every protocol;
- drops destinations of type local, broadcast and multicast, the IPv4 ranges written out in the spec, and **all** IPv6;
- has no exception for source port 3478. A reply to a spoofed source in a guest range is therefore dropped as well. That closes the reflection path of advise L1 for guest ranges. The first S2 attempt showed the mechanism: a reply to a client in a dropped range was dropped [S `verdict.md` S2];
- has **no** blanket exception. The only flows ever permitted are the control-only flows below, which are PROPOSED and not yet shown feasible;
- is one `nft` table of its own, `inet mjolnir_turn`, output hook, priority `-150`, `meta skuid`, so a drop there is final whatever ufw accepts and one ruleset covers both families [R] B2 (advise's first alternative), [S] the table loaded and dropped in a netns on the Framework laptop; `nft -c` accepted `meta skuid` on production's 6.8.0-151-generic kernel (dry run, tables unchanged);
- is keyed on the uid, not on the daemon's configured relay range, so editing the daemon file cannot detach it [R] B2 and blind take 2.

The daemon filter [R], [S]: `blacklist_peers` is `recommended` plus the host's public IPv4 and `::ffff:0:0/96`. A blacklist entry that is not in `recommended` was shown to refuse (`1.1.1.1` → 403, `advise-2026-11-25.txt` spike 6). `recommended` ranges shown to refuse: `172.16.9.9`, `240.0.1.1`, `0.1.2.3`, plus the earlier seven. **Not probed:** `192.0.0.0/24`, `198.18.0.0/15`.

**IPv4-mapped and IPv6 peers are not "refused by the blacklist".** On an IPv4 allocation they get `443 Peer Address Family Mismatch` before the blacklist runs [S `s1b-mapped.txt`] [R blind take]. That is a refusal and not the blacklist, and the text says so.

### Lifecycle invariant [R] B1, [P] F2

The table is installed before the daemon starts and exists whenever the daemon exists: start, restart, reboot, a reload of the table, and a failed install. A failed install fails the unit and nothing listens on 3478. The table is removed only after the process has exited. Inbound openings come after the daemon is active and a sweep has succeeded, and leave before the daemon is gone.

**If the daemon cannot start, cannot be controlled, or is stopped by the watchdog, it is unavailable and the filter stays intact.** Unavailability is the safe failure. A way around the filter is not.

#### Evidence, not diagnosis [S]

- Morphie, after the writable `run/` repair: with the table loaded in `ExecStartPre`, the beam did not bind 3478 within 49 s. With the table deleted it bound in 2 s. `eturnalctl sessions` as the service user inside the netns printed `Node is not running!` while the table was loaded and listed six sessions after deletion (`framework-morphie-2026-11-25.txt`).
- Framework, earlier: with the table, the beam bound after about 35 s. The same file records `Node is not running!` right after the daemon had accepted an Allocate and warns against reading that as proof the node was down (`framework-2026-11-25.txt`).
- These implicate filtering **in that configuration**. They do not identify the dropped tuple. The recorded exception was destination TCP 3470 only. A plausible, unshown explanation is that replies to the control client's ephemeral port were dropped. Name resolution and other startup connections are further hypotheses. No packet trace, syscall trace or tuple counters were kept.
- So the wording is "this lab ruleset failed". It is not "pre-start filtering is refuted" or impossible. The earlier text "distribution uses more than that port" overstated what was measured, and an earlier missing cookie home and unwritable `run/` were real faults that do not explain the remaining filtered run.
- No pinned eturnal source or package was found locally. The 1.12.3 `config/vm.args`, read read-only upstream by the reviewer, confirms loopback node and interface configuration. It does not establish every wrapper startup connection. No claim is made that a Unix control API ships, that an OTP flag cures the failure, or that the tag proves the tarball's contents.

#### Control strategy — PROPOSED, needs isolated feasibility [P]

The preferred path keeps the table installed before start. The control path is:

- a **dedicated control caller uid** that holds a root-provisioned protected copy of the TURN cookie ("Cookie arrangement", below), is not the daemon uid, which stays the filtered one, and is not the controller;
- a **pinned loopback daemon endpoint** (the distribution listener, 3470 on the tarball evidence), verified, not assumed;
- a narrowly verified **reply-direction allowance** for the daemon's answers on connections that the control uid opened to that endpoint.

What it must **not** be: a blanket loopback accept; a generic `ESTABLISHED` or `RELATED` accept ahead of the isolation drops; controller access to the host's `epmd`; a source-port exception, 3478 included. A numeric control-port exception must not admit relayed UDP to that port and must not relax the whole-uid destination policy for any other socket. New connections that the daemon originates toward host or guest services stay denied. A separate caller uid alone does not fix drops of the daemon's replies, and a destination-port allow alone does not allow the reverse flow. An output reply cannot learn the initiator's uid from its own socket owner, so if a reserved conntrack mark is used to recognise the reply, the experiment must show the mark is assigned only to the flow the control uid initiated, and test direction and tuple matching.

If startup needs other network access, first investigate pre-provisioned local name resolution and removing that dependency. Two alternatives need their own demonstrated feasibility and are **not** claimed to exist in the pinned package: private control inside an isolated network namespace, and a Unix or other private control transport. Switching to a Pion daemon is a new daemon decision after these fail, not an automatic fallback.

**Quarantine instead of pre-start** is allowed only with a concrete design that a separate review accepts: an explicit barrier already protects all client access (public, host, guest, existing flows and relay ports), the daemon has no route to forbidden host or guest destinations during initialization, only private operator control works, permanent isolation and shaping are installed and verified before an atomic release, any failure leaves quarantine with no usable allocation, and shutdown removes public reachability before protection. An absent public ACCEPT rule is not quarantine, because ufw's loopback and established accepts and guest paths defeat that argument. Starting unfiltered on the ordinary host network is rejected.

#### F2 feasibility experiment — one bounded gate

The exact steps of the next executable experiment are in [`spikes/f2-feasibility-probe.md`](spikes/f2-feasibility-probe.md). Summary: one isolated lab run with the exact pinned artefact, wrapper, arguments, environment, uid, cookie and run-directory permissions and the complete ruleset. Capture denied tuples and process and socket state through start and one sessions-and-disconnect transaction, in both packet directions and including resolver traffic. Run the same setup with and without the filter and compare. Stop after this diagnosis and one minimal correction. **Do not broaden accepts iteratively until startup works.** It must also show the chosen control path cannot carry a relayed peer packet into a protected host or guest endpoint. The Framework laptop was offline for this pass, so **the gate is pending** and nothing here claims it is met. This gate is separate from, and much smaller than, the release gates (ufw, reboot, flood, TCP, browser) in `tasks.md`.

### Kernel evidence and its gaps [S]

Proven (after a positive control: a relayed datagram reached a public peer, `framework-morphie-2026-11-25.txt`): fib local drops the host's own address, `127.0.0.1` and `10.200.0.1`; fib multicast drops `224.0.0.251`; prefix rules drop `10.1.2.3`, `172.16.9.9`, `240.0.1.1` — each +5 packets, listener 0, captures empty.

**Not proven:** broadcast (`192.168.50.255`, counter 0, eturnal counted 5 sent); ufw active with the same drops ahead of it (the run installed no usable ufw, and `ufw` inside nspawn changed nothing); a reboot; a guest TAP as a destination; the kernel inside a guest (6.12.8+ cannot load nft, so the filter lives on the host). `rp_filter` on the peer interface must be 0 in a lab or relayed packets vanish and look like drops.

The earlier `s2-counters.txt` observed a uid rule that was not source-port keyed; the per-port rule it was cited for never ran [R] M4. `tasks.md` is reworded to match.

## Who may hold a credential [D] D1

An operator list of owner ids. Until it names an owner, that owner gets no TURN credential on either route. The list is a root-owned file read on **every** mint, not application config, like the relay mint's `relay.env` [R] B5. A missing, unreadable, invalid or empty file means nobody. Its exact contract is in "Readiness file and allowlist file contracts" under the reaper **[A]**.

- `POST /api/turn/credentials`: scope `turn:relay` **and** the owner on the list. The scope is kept because it is already specified and costs nothing; it is not the gate (above).
- Room mint `ice_servers`: only when the owner is on the list and the room kind is protected (below).

Cost accepted by D1: a tenant has to ask to be added.

## Credential [D] D4

```
username   = "<unix expiry>:<class>.<owner id>"
credential = base64(HMAC-SHA1(secret, username))
```

- `<class>`: `c1` is a call credential for a **protected** room mint. `g1` is the general credential. `c2` is **reserved and not minted** (open-room section).
- `<owner id>` is `Mjolnir.Deploy.Owner.mint_owner/1` on the verified `sub`. A caller-supplied owner header or body field is ignored. `.` separates because a canonical base58 owner and the class cannot contain it.
- There is no room, participant or label in the username. **Consequence, stated once:** mints with equal owner, class, expiry and signing secret give byte-identical usernames and passwords, whatever the rooms or participants. "Same second" alone is not enough: a `c1` expiry is the room token's, so mints with different token expiries differ, and a secret rotation changes the password and leaves the username. The daemon cannot tell rooms apart at all. This is the decision, not a defect. It also makes the owner readable from every session line, which the reaper uses.
- The HMAC covers the whole username.
- `c1` expiry is no later than the room token's. `g1` expiry is `now + 3600` seconds **[A]**: the route reads no body field and offers no `ttl`, which also retires the draft's label question (advise M7).
- **Mint log line** [D] D4: sub, owner, class, expiry, and for a room mint the validated kind, the canonical root, the room and the participant. Never the secret, the credential or the HMAC. The username crosses the network in clear on 3478 and is journaled by eturnal; with D4 it holds no tenant label.

### Secret [R] M9

At least 32 bytes from the kernel generator, in `/var/lib/mjolnir/turn-mint/current`, `0600` root:root. The mint checks owner and mode and signs nothing on a failed check. The daemon config `/etc/mjolnir-turn/eturnal.yml` is `0640` root:`mjolnir-turn`, so a leaked config mints TURN credentials and cannot mint room tokens (a separate secret). The rotation script changes the secret list and nothing else in that YAML, and a test shows the rest byte-identical.

### Rotation [R] B4, [S] spike 2

- Overlap lasts the **longest credential life this mint can issue** plus 60 s: the larger of 3600 (`g1`) and `:relay_token_max_ttl` (3600 in `config/config.exs:258`), so 3660 s, not 660. The draft's 600 + 60 was the allocation lifetime and would drop a call up to 49 minutes early.
- A reload with a live allocation keeps it. Observed: new secret allocates, removed secret refuses a new Allocate, a held allocation stayed up and counted a packet after the removal. A Refresh after the removal returned `438 Stale Nonce` and the client did **not** retry with the new nonce, so that is not a final rejection and is not claimed as one. Malformed YAML on reload keeps 3478 listening and the old settings; on start it does not listen [S `advise-2026-11-25.txt` spike 2]. This replaces the draft's "not known".
- Emergency replacement [R]: new secret only, unit restarted, **every allocation dropped, host-wide**. Stated as such.

## Reaper [D] D3

**The spike numbers [S `advise-2026-11-25.txt` spike 1], eturnal 1.12.3 glibc:**

| Question | Observed |
|---|---|
| 11th and 12th Allocate on one username, key unset | both succeeded, 12 of 12 |
| 24 distinct usernames from one source | 24 of 24 allocated, no per-source refusal |
| `max_allocations: 2`, restart, 4 Allocates on one username, then 4 more usernames | 4 of 4 and 4 of 4. The key maps to `turn_max_allocations` and did not enforce |
| Granted lifetime when the client asks: omitted, 60, 3600, 4294967295 | 600 every time on Allocate. The Refresh grant was not tabulated |
| Lifetime ceiling key | `max_lifetime` is unknown to the schema. Reload kept the old config |
| `disconnect <username>` | removed 12 sessions. `disconnect` with no argument is a usage error. There is no disconnect-all |

Qualification of D3 against those numbers: **eturnal enforces no allocation bound and offers no lifetime ceiling, so the reaper is the only control, and `strict_expiry` plus eturnal's own keys are not controls.** D3's condition ("confirm against the spike numbers") is met in the direction D3 anticipated: keep eturnal and build the reaper. It does not support dropping the Pion option from the record; it removes the case for choosing it now.

### The cleanup policy [P], adopted from the architecture review

The sweep is a bounded **detection and cleanup** policy. It is not a quota and not fairness. These are the parent's choices, not Duke's words. The second review (`reviews/2026-12-02-architecture-ebb2b2d9.md`, R1–R3) is adopted in the same way.

- **Threshold.** 10 allocations per canonical owner, **summed across every username and class**. At exactly 10, no eviction for the count. At more than 10, disconnect **all exact usernames of that owner** from the snapshot. Expired usernames are disconnected independently, and exactly 10 does not exempt an owner from expiry cleanup. A duplicated username line counts as sessions and is disconnected once. Other owners are left alone.
- **One transaction, zero cleanup retries [P].** One initial snapshot, one disconnect per **distinct** selected username, and one fresh verification snapshot, all inside the 5-second transaction. There is **no cleanup retry of any kind**. A sweep never loops until it looks clean.
- **Verification [P].** On the fresh snapshot the sweep proves all three: (1) no expired username remains, judged at verification time; (2) no session remains for any owner selected for over-limit eviction, **including under a username that did not exist in the first snapshot**; (3) no owner in the verification snapshot is over 10. A violation, a malformed, truncated or inconsistent listing, or any inability to prove these fails the host closed (below). The two snapshots need not match: innocent concurrent unexpired allocations by non-target owners are allowed. Condition (3) means an owner who newly crosses 10 between the snapshots fails the host closed and is not cleaned in a second cycle. That availability cost is accepted.
- **Second over-limit observation [P].** Within **one daemon activation**, the first time an owner is observed over 10 the sweep evicts and verifies. The **second** observation of the same owner in that activation fails the host closed **without another cleanup cycle**. The sweep keeps a bounded set of owners previously observed over-limit in this activation: at most **1,024** owners, in a root-owned activation-keyed state file under the file rules below. Overflow of that bound, an unreadable or invalid or foreign-activation state file, and loss of the reaper's state all fail closed, and the set is never silently forgotten. A clean sweep does **not** reset it. Only an explicit recovery into a **new daemon activation** resets it. This is blunt and finite on purpose.
- **Cadence.** At most 60 seconds between sweep starts, timer accuracy and jitter included. The initial sweep of an activation runs before availability is advertised. Sweeps do not overlap. `eturnalctl` is called with argument arrays, never with session text interpolated into a shell. Captured output is bounded. The sweep rejects truncation, malformed usernames, a missing total and an inconsistent snapshot.
- **Transaction deadline [P].** The 5-second limit is enforced by the service manager and by an independent watchdog deadline, not by the worker. The sweep is a **foreground oneshot** that stays in its `activating` phase through completed verification **and** publication: it does not fork the transaction into the background, does not exit before publication, and uses no `RemainAfterExit`. It has `TimeoutStartSec=5` and `TimeoutStartFailureMode=kill`, so an overdue start is killed at once and no `TimeoutStopSec` grace is added to the 5 seconds. These are documented systemd semantics, **not a host observation**. `OnFailure=` is not relied on for the deadline, because it fires on entry into the failed state and is not a guaranteed callback at the deadline. Before each sweep is dispatched, the independent `CLOCK_BOOTTIME` watchdog arms a deadline at **sweep start plus 5 seconds**. At that deadline the failure path runs and completes within an **additional 5 seconds** without waiting for the worker's exit, its post-stop hooks, or the publication lock **[P]**. A hung or killed worker is therefore caught at its own deadline even when the previous readiness file is still fresh.
- **Fail closed.** Every failure above: invalidate readiness at once, latch FAILED for this activation, withdraw availability (the room mint omits `ice_servers`, the general route is unavailable), and run the independent stop. Recovery is only an explicit new activation, with a fresh bootstrap and a first successful sweep. A failure loop is not restarted into public availability automatically. The repeat count that this contract used to leave open is therefore **two observations per owner per activation**.
- **Window.** The proposed maximum post-expiry relay window is **70 seconds** with a progressing host clock: at most 60 until the next sweep start, 5 for cleanup, 5 for a fail-closed stop. It is a **target until measured**. Not observed.
- **Control caller.** The sweep calls `eturnalctl` as a dedicated control uid through the control path in "Egress filter". The root sweep wrapper parses the output and writes readiness.
- **Collateral.** `disconnect` takes one exact username, so siblings that share it are evicted too. No per-participant fairness is promised.

**Residuals, stated.** One clean verification snapshot cannot prevent a later Allocate, and no race-free admission is claimed. The daemon admits allocations between sweeps. A holder can exceed 10, occupy the whole port pool, and reallocate after eviction. Removing mint permission does not revoke issued HMAC credentials. The failure race itself is not retried until it disappears. A single over-limit owner on a second occasion stops the service for every owner. That availability cost is explicit.

### Cookie arrangement [P], reconciling the daemon and the control uid

The daemon's `.erlang.cookie` stays readable by the daemon user only. The control uid gets a **root-provisioned protected copy** that only the control uid can read. The controller (the BEAM that mints) never holds it, and neither uid has any access to the mint secret or `/etc/mjolnir-turn/eturnal.yml`. Holding the distribution cookie is a **trusted control capability**, not read-only access to session data: it can run any control command on the node. The control uid is therefore dedicated, unprivileged, and used by nothing else. Isolation is not relaxed to make the control tool work, and the F2 run uses exactly this arrangement.

### Activation, readiness states and the file contracts [A]/[P]

Routine choices of the author, and the parent's adoption of the review's lifecycle, for the fresh review to check.

**States.** `BOOTSTRAPPING`, `READY`, `FAILED`.
- A **daemon activation** is one daemon start in one boot. A root start helper generates a fresh 128-bit random activation id for each start and writes the `BOOTSTRAPPING` record **before** the daemon launches. Readiness is invalidated before every start, restart and stop.
- `BOOTSTRAPPING` lasts at most **60 seconds** from daemon launch, with the inbound openings **closed** throughout. It becomes `READY` only on the first sweep success, whose own transaction is at most 5 seconds. The normal readiness deadline is armed on that first success, with no public-access gap before it. A bootstrap that misses 60 seconds, or whose first sweep fails, becomes `FAILED` and the stop path runs within 5 seconds. The 60-second figure is a proposal, not a measurement (the lab saw 35 and 49 seconds, which conflict).
- `FAILED` is **latched** for the activation. Nothing restores `READY` in it.
- **Old and overdue workers never publish.** Publishing takes one exclusive lock. Under that lock a worker re-reads the current activation and state and checks the **deadline** as well as the activation: it publishes only if its activation is current, the state is not `FAILED`, no failure latch exists, and it is **not past its deadline**. A late successful writer after a failure, a restart or its own deadline changes nothing. The failure path **does not wait for that lock** (next): it terminates the cgroup first, so a hung worker holding the lock cannot delay the stop. Before an explicit recovery starts a new activation, every old sweep and control process is **quiesced**: they run in the sweep unit's own cgroup, which is killed and confirmed empty, so an old in-flight control command cannot act on the new daemon even though its eventual write would be rejected. If quiescence, or the integrity of the publication state, cannot be proved, the service **stays unavailable**.

**Clocks [P].** Readiness age uses `CLOCK_BOOTTIME` in milliseconds (the host uptime that `/proc/uptime` reports), chosen because it keeps counting across suspend. The watchdog uses the same clock for absolute deadlines. Expiry uses Unix time. Ready only when `0 <= age < 65,000 ms`, where age is the current uptime minus the sweep start uptime.

*Conservative explicit clock comparison.* Let `b` be the BOOTTIME delta in whole milliseconds, `f = floor(b / 1000)`, and `u` the Unix delta in whole seconds. The comparison passes only when **`max(0, f - 1) <= u <= f + 2`**. The Unix time is a whole-second sample taken separately from the millisecond BOOTTIME sample, so each side carries up to one second of truncation and sampling skew. That is the whole-second quantization the lower and upper bounds allow. The `+2` upper side keeps the earlier two-second forward allowance. A non-negative `u` is implied. There is no absolute-difference check, and no check that treats a wall clock behind the sweep as forward drift. A future timestamp or a negative delta is invalid.

*What this does and does not detect.* It bounds wall-clock progress against BOOTTIME on both sides. It is **not** a claim to detect every backward or forward step: a step whose net effect keeps `u` inside the window, for example one of roughly a second or two, passes. Detecting every discontinuity would need an independent discontinuity signal, which this contract does not claim. Worked example that must fail closed: a sweep records Unix 1000, 30 s of BOOTTIME later the wall clock has stepped back 20 s and reads 1010. Then `f = 30`, `u = 10`, the lower bound is 29, and `10 < 29` fails.

*Two places apply the same bounds, and they compare different things [P, superseding the fixed activation anchor].* (1) The **mint** compares the current pair with the sweep start pair in the readiness file. That sweep start is recent by construction: readiness is invalid beyond 65 seconds, so the mint comparison spans at most that window. (2) The **watchdog** keeps its **own previous successful sample**, one (Unix seconds, BOOTTIME ms) pair, in root state that a sweep cannot write and cannot rebase. At each sample it compares the **current pair with that previous successful sample** using the same `max(0, f - 1) <= u <= f + 2` bounds, where `f` and `u` are the BOOTTIME and Unix deltas between those two samples. A pass stores the current pair as the new previous sample. A **failed comparison latches `FAILED` for the activation and never rebases**: the failing pair is not stored, and nothing restores the sample until an explicit **new activation initializes it** at launch. The sweep does not decide readiness and does not touch the sample. The earlier fixed activation anchor is **withdrawn**: ordinary NTP slew then no longer accumulates against a fixed point, because each comparison spans one sampling interval.

*Sampling cadence.* The watchdog samples at most **1 second** apart, with polling and scheduling jitter **included** in that 1 second. Sampling does not lengthen any existing deadline: the absolute `CLOCK_BOOTTIME` deadlines (sweep start plus 5, launch plus 60, previous success plus 65) act at the deadline and do not wait for the next sample, so there is **no extra second after a deadline**. For a clock deviation, detection latency is at most one sampling interval after the step, and the 5-second stop budget starts at the failing sample.

*Limits of sample detection, stated.* Detection is limited to what a bounded sample interval can show. A step that leaves `u` inside the window (about a second or two) passes. A **negative Unix delta always fails**, whatever `f` is, because the lower bound is never below zero. **Slow drift is not detected**: each comparison spans one interval and no cumulative total is kept, and **no proportional or cumulative allowance exists**. A watchdog that stops making progress is covered by an independent service-manager failure policy, not by its own sampling. **[P]** Configure the watchdog with `WatchdogSec=2s`, `WatchdogSignal=SIGKILL`, `KillMode=control-group`, `SendSIGKILL=yes`, and no automatic restart. Only progress of the actual deadline/sampling loop emits its watchdog heartbeat, at intervals no greater than 500 ms. The daemon has both `BindsTo=` and `After=` dependencies on that watchdog unit, `TimeoutStopSec=1s`, `KillMode=control-group`, `SendSIGKILL=yes`, and no automatic restart. Neither unit has an abort/core-dump grace or a blocking stop/post-stop hook on this failure path. The total from loss of watchdog progress or watchdog death to termination of the daemon cgroup and all its sockets is at most five seconds, including the two-second detection allowance, dependent stop dispatch, the one-second daemon stop allowance and all scheduling overhead. The remaining two seconds are a budget, not an extra timer. No lock or worker-exit wait may extend it. Retain egress protection and require explicit new activation for recovery. These are required configuration and measurement targets, **not observed host guarantees**; failure to meet the total blocks release. The mint's readiness comparison is unchanged: current against a recent sweep start inside the 65-second window.

*Worked example that must fail closed.* A sweep records Unix 1000. Thirty seconds of BOOTTIME later the wall clock has stepped back 20 seconds and reads 1010. The mint comparison fails (`f = 30`, `u = 10`, lower bound 29). If a rebase is then attempted by publishing a fresh sweep pair at 1010, the mint would accept that new pair, which is why the mint is not the detector. The watchdog's next sample compares the stepped clock with its previous successful sample about a second earlier, finds a **negative** Unix delta, latches `FAILED`, and stops the daemon, whatever the sweep or the mint did. The 70-second target holds only for a progressing host clock and is measured later, not observed.

**Watchdog [P].** An independent root unit, not the sweep service, with absolute `CLOCK_BOOTTIME` deadlines and not a once-a-second poll. It acts on: a reported failure; a sweep that has not completed publication at its start plus 5 seconds (armed **before** the sweep is dispatched); a missed first-sweep deadline (launch plus 60 seconds); a missed success deadline (previous successful sweep start plus 65 seconds); a clock deviation against its own previous successful sample (above); and a missing, stale or invalid file while the daemon runs. The **5 seconds is a budget for everything after the trigger**: waking, scheduling, removing the inbound openings, and terminating the daemon. It never waits for the worker to exit, for post-stop hooks, or for the publication lock. The firewall operation has its own timeout **[A]** of 2 seconds, and its error or timeout **does not delay or replace termination**: the daemon's whole cgroup is killed, and no relay or listening socket of the daemon may survive the deadline. The failure path then creates an atomic **failure latch** for the activation, then invalidates the readiness file if the lock allows within the budget **[A]**. The mint treats a latch for the current activation as not ready, so a lock held by a hung worker cannot leave the service advertised. Removing the public accepts alone does not stop an established flow, so it is never the stop. The egress table is retained throughout. The unit has no automatic restart.

The sweep and the mint share only the readiness file. Neither calls the other.

## Rate cap [D] D5, [P] cap correction

25 Mbit/s, host-wide on the uid, knob `:turn_rate_mbit`, default 25. Cost accepted by D5: about five relayed video calls at once on the host; worst case about 270 GB a day (advise decision 5).

**Scope [P]:** all public egress of the daemon uid in **one shared aggregate** budget: peer-bound traffic, client-bound ChannelData and Data indications (which return to the client over the allocation's transport, including UDP 3478 [RFC 8656 sections 3.2, 11.3, 12.7]), and control replies. There is **no port exemption**. Control replies may be prioritized only inside the aggregate. Loopback control traffic is not public egress. No kernel-filter exemption is introduced and D2 is untouched.

**Evidence, and why it does not yet prove the cap [S].** The spiked mechanism (`tc` HTB on fwmark `0x25`, set by an owner match for the uid that **excluded UDP source port 3478**) held a laptop peer to 23.99 Mbit/s against 858.72 Mbit/s uncapped over 20 s, and an Allocate and a Refresh succeeded [`framework-morphie-2026-11-25.txt`]. That measured the peer direction with 3478 excluded. It does not show a 25 Mbit/s aggregate. cgroup v2 has no packet bandwidth controller.

**Burst, proposed [A], not measured.** A token bucket of 64 KiB (about 21 ms at 25 Mbit/s) for both burst and cburst. Stated so the gate is concrete: a zero-burst instantaneous claim is impossible and is not made.

**Measurement gate, owed before test-release acceptance.** With both directions loaded at once (peer-bound and client-bound, plus control exchanges), over 20-second windows: mean uid egress at or below 25 Mbit/s, any one-second window at or below 25 Mbit/s plus the burst (3,125,000 + 65,536 bytes), and an Allocate and a Refresh still complete. A failed budget prevents release and may force a revised plan. A byte shaper bounds neither packet rate nor shared conntrack state, so CPU, memory, task and conntrack pressure are separate release measurements.

The cap lives in the same install and remove path as the egress table. **[OPEN]** its lab observation on the production kernel (present when the unit is up, gone when removed) is owed.

## Room mint [R] B5

"Configured" is a set of facts read from root-owned files on every mint: TURN enabled, a host name, a secret that passes the owner and mode check, the service **ready** (the readiness file valid, in state `READY`, for the current boot and activation, and `0 <= age < 65,000 ms`, above), and the owner on the list. **Any** failure (file absent, disabled, secret missing or wrong mode, not ready, owner not listed, or room kind open) omits `ice_servers` and changes nothing else in the response or its status. A TURN fault never turns a room mint into a 503, because TURN is optional and the mint is live.

`POST /api/turn/credentials` [A] (advise L5): reads no body. Response keys `ice_servers` (URLs for `:turn_host` on UDP and TCP 3478, `username`, `credential`) and `expires_at`. `Cache-Control: no-store`. Order of refusal: the room mint's, then principal kind (operator and sites 403), then scope, then a `sub` that is not a canonical owner (403), then the owner not on the list (403 `turn_owner_not_allowed`), then TURN unavailable, including not ready (503 `turn_unavailable`, with no detail that names a file).

## Open-room TURN identity (`mjolnir-rurh.10.1`)

**Held. Parent choice F1 = C, 2026-12-02 [P].** The room mint omits TURN entirely for an open room. Not a `c1`, not anything. `c2` stays reserved and is not minted. This closes F1 for the base TURN plan and does **not** complete `.10.1`. It does not block protected-room and general TURN once the other findings are resolved. Nothing here overrides Duke's D4.

### The collision

`add-open-room-kind` (accepted design D5, `openspec/changes/archive/2026-12-02-add-open-room-kind/design.md:55`, archived 2026-12-02; boxes `tasks.md:56` and `:69`; the `.10.1` description) expects the TURN task to add class `c2` with the grammar `<unix>:c2.<owner>.<room>.<participant>`, "`<room>` the display name and no tilde", so that "equal expiry, owner, room, and participant then still differ by class", and to add an equal-expiry sibling-inequality test and a delimiter/collision test. Duke's D4 makes the username `<unix>:<class>.<owner>`. The two cannot both stand. Concretely:

1. **Grammar.** D5's `c2` puts `.room.participant` in a username that D4 forbids. `c2` as D5 wrote it cannot be minted.
2. **Sibling inequality is cross-kind only.** Under D4, at equal owner and equal expiry, a protected room and an open room differ only by class (`c1` vs `c2`). Two rooms of the **same** class, or two participants of one room, at equal owner, class, expiry and signing secret have a byte-identical username and password. D5's test premise (room and participant make siblings differ) is false for same-class siblings.
3. **The root cannot be a username segment.** The signed open root `t/<owner>/~open/<room>` has `/` and `~`, neither in the room alphabet nor safe next to the `.` separator. The daemon sees no root of either kind. The root and the room live in the mint log only.
4. **This change's old text gave an open room a `c1`.** "Room mint → `c1`" was unconditional. D5 forbids handing a `c1` username to an open room. The room-mint rule (kind open → no `ice_servers`) closes that.
5. **The bead's wording.** `.10.1` says "implement/reconcile accepted c2 owner/room/participant encoding". That presupposes the encoding D4 removed.

### Future A — a compatible contract, not adopted [P]

Username `<expiry>:c2.<owner>` follows D4: it separates protected from open at equal owner and expiry without a wire-visible room or participant. In the review's reading, adopting it does not re-open D4. Issuance still needs, in order: an explicit recorded parent adoption; an amendment of `add-open-room-kind` D5 (`design.md:55`, `tasks.md:56` and `:69`) and of the `.10.1` description that replaces the grammar **and** its test obligations together, so no checked handoff is silently reinterpreted, with every non-TURN full-root requirement preserved; and a review. Another lane's files are not edited by this change.

Tests A would owe, listed so the future contract is complete:

- Equal owner and **equal expiry**: `c1` and `c2` usernames differ, each credential verified against its full username.
- Equal owner, class, expiry and signing secret: different rooms or participants give byte-identical usernames and passwords, for both call classes. "Same second" alone is not enough when the requested token expiries differ or a rotation changed the secret.
- Canonical owner and class delimiter validation. No room, participant, root or random suffix is added to restore inequality.
- Mint logs identify the set of mints that share a username. They cannot attribute one allocation to one room or participant when a credential is shared. Class separation is neither per-room accounting nor a daemon peer ACL.
- Existing expiry and reaper behavior holds, and no TURN credential grants MoQ rights.

Future `.10.1` has its own finite pre-issuance gate: explicit parent adoption of A, the D5, TURN and bead amendments, and review with the tests above. Option B (let `c2` alone carry room and participant) needs an explicit change to D4 and is not recommended. It would put open room names and participant labels in clear on the wire and in the journal. Open TURN stays withheld until A clears that gate. TURN grants no MoQ rights in any case: a TURN credential is not a room token and admits nothing to the relay.

## Threat table

| Who | Can | Cannot |
|---|---|---|
| Owner on the list, user principal, scope `turn:relay` | Mint a `g1` credential naming their own owner. Allocate and relay to a public address. Refresh until the username timestamp. Keep sending on an existing allocation until the reaper evicts it, or, if the reaper is down, until its granted lifetime ends (observed 600 s on Allocate). | Mint for another owner. Edit the owner in a username and pass HMAC. Reach a blacklisted peer (403) or, with the daemon filter off, a relayed packet past the whole-uid drop. Read the secret. Mint a room token. |
| Owner on the list, scope `relay:join` only, protected room | Receive a `c1` username in `ice_servers`. Same relay reach as `g1`: eturnal has one peer list. | Call `POST /api/turn/credentials`. Confine `c1` to one host port. |
| Any signed-in user not on the list | Nothing from this service. The route is 403 and the room mint omits `ice_servers`. | Hold a relay port. |
| Anyone in an open room | Nothing from this service. Open rooms get no TURN credential. | |
| Unauthenticated internet host | Send STUN Binding (28→44 bytes, 1.57×) and Allocate (28→92 bytes, 3.29×) and receive the reply. 1000 unauthenticated Allocates left no session [S]. | Allocate, create a permission, relay a packet. |
| Holder of an expired username, no prior allocation | Nothing beyond the unauthenticated host (401). | |
| Holder of an expired username who allocated earlier | Send to peers already permitted until the reaper evicts the allocation. | Refresh. Allocate again. |
| Holder of another tenant's credential | Use it as a bearer token until its timestamp (new allocations) and until eviction (existing). | Change owner, class or expiry. Reach a blacklisted peer. |

`turn:relay` is held by every signed-in user (advise B3). The allowlist, not the scope, is what stops "any free account holds ports".

## Not covered

- TCP 443 and TLS 5349. No certificate work.
- IPv6 relay allocations, by design (D9 of the ADR).
- **TURN metering and per-owner byte caps.** None exists. The allowlist and the 25 Mbit/s cap stand in for it. A TURN meter needs its own approved specification.
- Open-room TURN credentials and the `c2` mapping (above).
- A guest's published UDP port as a legal peer. The drop forbids it on purpose.
- Closing a live allocation at the username timestamp. The reaper does it within its window.
- Per-packet distinction between `c1` and `g1`.
- **The same-host WebRTC edge.** As designed, nothing on the host is reachable through TURN, the edge included. A relay-only browser therefore cannot reach an edge on this host until a later change (`mjolnir-rurh.16`) opens an exception in **both** filters. If eturnal's allow entry is per address and not per port, then from the day that exception lands the daemon filter stops protecting the host's public address, and the kernel filter is the only filter for every other UDP port on it [R] M10. That later change re-opens this contract and its advise.
- Memory under an unauthenticated flood (advise L1) and the conntrack load of one allocation sending to many ports (advise L2). The cap bounds bytes, not tuples.

## Limits

- An expired or stolen credential's existing allocation survives until the next sweep evicts it. The proposed maximum is 70 seconds after expiry with a progressing clock (60 until the next sweep start, 5 for cleanup, 5 for a fail-closed stop). That is arithmetic, not measured. If the reaper hangs, the independent watchdog stops the daemon within 5 seconds of the 65-second staleness deadline.
- The reaper is bounded detection and cleanup, not a hard maximum and not an instant quota. Between sweeps the daemon admits allocations. A credential holder can exceed 10, occupy the whole relay port pool, and allocate again after eviction. Removing a mint permission does not revoke an HMAC credential already issued.
- Eviction is by whole username, so a sibling call that shares the username is evicted too. There is no per-participant fairness and no selective eviction.
- A failed sweep, a failed disconnect or a failed verification withdraws availability for every owner on the host and stops the daemon. That availability cost is accepted. If an instantaneous per-owner ceiling is ever required, eturnal plus external polling does not meet it and the admission mechanism has to be reconsidered.
- eturnal enforces no allocation bound and no lifetime ceiling (observed). All bounds are the reaper's.
- The rate cap is host-wide, not per owner. It covers all public egress of the daemon uid with a token-bucket burst that is proposed and not yet measured.
- Unauthenticated amplification is 1.6× (Binding) and 3.3× (Allocate). Those replies fall inside the cap.
- Overlap-range checks run at deploy only.
- `strict_expiry` stops a new Allocate and a Refresh and does not close a live allocation.
- The kernel filter has no ufw-active run, no reboot run and no broadcast proof. The control path under the whole-uid table has no working demonstration (F2).
- Class separation is neither per-room accounting nor a daemon peer ACL. Mint logs identify the set of mints that share a username and cannot attribute one allocation to one room or participant.

## Unverified hypotheses

Each is a claim this text relies on that no observation here supports. A fresh review should not accept them as read.

1. A drop in an `nft` base chain at priority `-150` stays final with ufw active on production. Not run.
2. A control path exists that lets the pinned artefact bind and answer `eturnalctl` with the whole-uid table loaded, using only the narrow flows in the proposed strategy. One lab ruleset failed. No tuple was identified. Unknown, and the F2 feasibility gate decides it.
3. The 25 Mbit/s mechanism, extended to all public egress of the uid, holds in aggregate in both directions. Only the peer direction was measured, with source port 3478 excluded.
4. The Refresh lifetime grant equals the Allocate grant (600).
5. The tarball behaves on the production host as on morphie (listeners, cookie, no third-party packet at start).
6. `RestrictAddressFamilies` can exclude `AF_INET6` without breaking the beam. Untried.
7. The DNS names resolve to `45.76.77.97` today. Duke said so and the bead records a `dig` on 2026-11-25. This amendment ran no lookup.
8. The proposed 70-second post-expiry window holds under a progressing host clock. It is arithmetic over the deadlines, and a **target until measured**, not an observation. The 60-second bootstrap bound is likewise a proposal: the lab's two start times (35 s and 49 s without a bind) conflict.
9. A Refresh with a removed secret is finally rejected. The one observation is `438 Stale Nonce` with no retry on the new nonce, which is not a final rejection.

## Process

Same shape as the relay. `systemd/mjolnir-turn.service`, `User=mjolnir-turn`. `deploy.sh --turn` verifies the tarball hash, installs under `/usr/local/lib/mjolnir-turn/`, writes the unit, the YAML, the egress table, the cap, the sweep service and timer, and the watchdog, and does not call `systemctl restart mjolnir`. Start order: egress table, daemon, one successful sweep, readiness file, inbound openings. Removing TURN removes the inbound openings first, stops the daemon, and only then deletes the table, the cap and the timers. A failed enable opens nothing.

## Licensing

eturnal is Apache-2.0 and stays its own process. Host code we write (mint, scripts, unit, reaper) is AGPL-3.0-or-later like the rest of the host. No eturnal source is copied into the tree.

## Tests the implementation writes first

Each fails until the code exists. None is in the tree now: this change stops at the contract.

- `test/mjolnir/turn/mint_test.exs`: owner from `sub`, header ignored, HMAC matches the username, expired timestamp, `c1` and `g1` shape (owner only, no room, no participant), `c2` never produced, equal owner, class, expiry and signing secret give byte-identical username and password for different rooms and participants, different expiry or class give different usernames, a secret change keeps the username and changes the password, secret absent or wrong mode.
- `test/mjolnir/api/turn_credentials_test.exs`: scope, wrong principal kind, owner not on the list is 403, the list-file contract (every invalid form is nobody), the readiness-file contract (stale, the 1000/1010 example with a 30 s BOOTTIME delta, the watchdog's previous successful sample never rebased by a sweep, a negative Unix delta always failing, wrong boot id, wrong owner or mode, clock discontinuity), `Cache-Control: no-store`, the log without the credential, `ice_servers` present for a listed owner on a protected room when ready and absent for an unlisted owner, an open room, a non-ready service and every TURN fault, with the rest of the response unchanged.
- `test/mjolnir/turn/rules_test.exs`: the pure rule builder for the egress table (whole uid, no source-port clause, written ranges, all IPv6, no blanket loopback accept, no generic established accept ahead of the drops) and the overlap refusal.
- A sweep test over recorded `eturnalctl sessions` output: owner totals summed across usernames and classes, exactly 10 evicts nothing and 11 evicts every username of that owner, expired usernames evicted independently, duplicate lines counted and disconnected once, other owners untouched, truncated, malformed, oversized, missing-total and inconsistent listings fail the sweep, deadlines, stale readiness, overlapping sweeps refused, clock discontinuity.
- The kernel drop, the cap, the control path and the lifecycle stay lab observations with repeatable scripts beside `scripts/test-relay-stop.sh`, on a host with ufw active [R] required change 2.
