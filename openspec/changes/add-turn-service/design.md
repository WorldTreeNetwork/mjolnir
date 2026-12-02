# add-turn-service — design

Nodes A and B of `docs/plans/webrtc-turn-sfu.md`. Spikes: [`spikes/verdict.md`](spikes/verdict.md). Review: [`reviews/2026-11-25-advise.md`](reviews/2026-11-25-advise.md) (send-back) and its [blind take](reviews/2026-11-25-advise-blind.md). Orchestrator record: [`steer.md`](steer.md).

> **AMENDED 2026-12-01.** This text replaces the 2026-11-25 draft. It records Duke's five decisions of 2026-11-25 exactly, and repairs the send-back. It adds no policy of its own. Every statement carries a source tag. Where no source exists the statement is **OPEN** and nothing is built on it. This contract is **not accepted**. A fresh advise (Astra) is owed. Production enable is unanswered. No product code exists or is authorized by this text.

Source tags used below:

- **[D]** Duke, 2026-11-25, "sounds good. dns is set. also for rtc." recorded as accepting the five recommendations of the advise (bead `mjolnir-rurh.10`).
- **[R]** a required change of the send-back advise (`reviews/2026-11-25-advise.md`), applied as written.
- **[S]** a spike observation, with the evidence file named.
- **[A]** proposed by this amendment to make a rule testable. Not decided by Duke. The fresh advise looks at each.
- **[OPEN]** no source. Listed in `steer.md` as a fork or an owed spike.

## Decisions recorded (Duke, 2026-11-25)

| # | Decision | Where it lands |
|---|---|---|
| D1 | TURN credentials go to an **operator list of owner ids** until appropriate TURN metering exists. | Credential, "Who may hold a credential" |
| D2 | **Guests and the host are not TURN clients.** The kernel filter covers the whole daemon uid. **No source-port-3478 exemption.** | Egress filter |
| D3 | **eturnal with a reaper.** `strict_expiry` alone is insufficient. To be confirmed against the allocation-limit spike numbers. | Reaper, below. The numbers are in the table there |
| D4 | The username carries **expiry, class and owner only**. Room and participant go in the mint log. | Credential |
| D5 | **Host-wide cap 25 Mbit/s** until metering. | Rate cap |

Not answered, and not decided here: production enable on `45.76.77.97`. Also not individually confirmed by Duke: the unit shape, the port list and the REST scheme (advise decision 6). They stay the architect's recommendations (eturnal subject to D3).

### What "until metering" means

`mjolnir-rurh.4` (relay-limits-metering) is closed and folded as `openspec/specs/relay-metering/spec.md`. That spec governs the MoQ relay and has no TURN content (checked 2026-12-01: no whole-word `turn`, `TURN` or `eturnal` occurs in it; the substring only appears inside words such as "return"). The orchestrator's rule, 2026-12-01: closing `.4` does not remove the owner allowlist (D1) or the 25 Mbit/s cap (D5). **Both stay until a TURN-specific meter is specified and Duke approves it.** The 2026-11-25 plan text that says per-owner TURN caps "arrive with `mjolnir-rurh.4`" is stale and is marked so in the plan.

## What changed from the 2026-11-25 draft, and why

| Draft said | Now | Source |
|---|---|---|
| username `<unix>:<class>.<owner>[.<room>.<participant>]`, `g1` with an optional label | `<unix>:<class>.<owner>` only | [D] D4 |
| scope `turn:relay` is the gate | scope **and** the owner allowlist. The scope alone gates nobody: every verified user JWT holds every scope (`lib/mjolnir/api/auth.ex:51`, `:250`, advise B3) | [D] D1, [R] |
| kernel filter matches uid **and** source port 61000–65535 | whole uid, every protocol, no relay-port reference, no 3478 exemption | [D] D2, [R] B2 |
| rules added after the unit is active | the egress filter exists whenever the daemon exists (invariant). Mechanism open, see "Egress filter" | [R] B1, [S] |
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
- has exactly one candidate exception, loopback to the daemon's own distribution, and that exception is **OPEN** (below);
- is one `nft` table of its own, `inet mjolnir_turn`, output hook, priority `-150`, `meta skuid`, so a drop there is final whatever ufw accepts and one ruleset covers both families [R] B2 (advise's first alternative), [S] the table loaded and dropped in a netns on the Framework laptop; `nft -c` accepted `meta skuid` on production's 6.8.0-151-generic kernel (dry run, tables unchanged);
- is keyed on the uid, not on the daemon's configured relay range, so editing the daemon file cannot detach it [R] B2 and blind take 2.

The daemon filter [R], [S]: `blacklist_peers` is `recommended` plus the host's public IPv4 and `::ffff:0:0/96`. A blacklist entry that is not in `recommended` was shown to refuse (`1.1.1.1` → 403, `advise-2026-11-25.txt` spike 6). `recommended` ranges shown to refuse: `172.16.9.9`, `240.0.1.1`, `0.1.2.3`, plus the earlier seven. **Not probed:** `192.0.0.0/24`, `198.18.0.0/15`.

**IPv4-mapped and IPv6 peers are not "refused by the blacklist".** On an IPv4 allocation they get `443 Peer Address Family Mismatch` before the blacklist runs [S `s1b-mapped.txt`] [R blind take]. That is a refusal and not the blacklist, and the text says so.

### Lifecycle invariant [R] B1

There is no moment at which the daemon process exists and the egress table does not: start, restart, reboot, a reload of the table, and a failed install. A failed install fails the unit and nothing listens on 3478. Inbound openings come after the daemon is active and leave before it is gone.

**This invariant cannot be met by the mechanism the review asked for, and no replacement is chosen.** The lab found:

- With the whole-uid table loaded in `ExecStartPre`, the beam stayed in `erl_child_setup` and never bound 3478 (49 s). With the table absent, it listened in 2 s [S `framework-morphie-2026-11-25.txt`, "Startup versus the filter — refuted"].
- While the table was loaded, `eturnalctl sessions` as the service user printed `Node is not running!`. A TCP 3470 accept was not enough for distribution [S same].

So **OPEN R-1**: how the daemon becomes ready, and how the operator and the reaper list sessions, while the whole-uid drop is installed. The invariant stays in the spec as the requirement. The mechanism is a fork for the parent (steer.md, fork F2). No claim of satisfaction is made.

### Kernel evidence and its gaps [S]

Proven (after a positive control: a relayed datagram reached a public peer, `framework-morphie-2026-11-25.txt`): fib local drops the host's own address, `127.0.0.1` and `10.200.0.1`; fib multicast drops `224.0.0.251`; prefix rules drop `10.1.2.3`, `172.16.9.9`, `240.0.1.1` — each +5 packets, listener 0, captures empty.

**Not proven:** broadcast (`192.168.50.255`, counter 0, eturnal counted 5 sent); ufw active with the same drops ahead of it (the run installed no usable ufw, and `ufw` inside nspawn changed nothing); a reboot; a guest TAP as a destination; the kernel inside a guest (6.12.8+ cannot load nft, so the filter lives on the host). `rp_filter` on the peer interface must be 0 in a lab or relayed packets vanish and look like drops.

The earlier `s2-counters.txt` observed a uid rule that was not source-port keyed; the per-port rule it was cited for never ran [R] M4. `tasks.md` is reworded to match.

## Who may hold a credential [D] D1

An operator list of owner ids. Until it names an owner, that owner gets no TURN credential on either route. The list is a root-owned file read on **every** mint, not application config, like the relay mint's `relay.env` [R] B5. A missing, unreadable or empty file means nobody. Its path and line format are fixed in the implementation task and recorded here before accept **[A]**.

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
- There is no room, participant or label in the username. **Consequence, stated once:** two mints by one owner of one class in one second give byte-identical usernames and credentials, whatever the rooms. The daemon cannot tell rooms apart at all. This is the decision, not a defect. It also makes the owner readable from every session line, which the reaper uses.
- The HMAC covers the whole username.
- `c1` expiry is no later than the room token's. `g1` expiry is `now + 3600` seconds **[A]**: the route reads no body field and offers no `ttl`, which also retires the draft's label question (advise M7).
- **Mint log line** [D] D4: sub, owner, class, expiry, and for a room mint the validated kind, the canonical root, the room and the participant. Never the secret, the credential or the HMAC. The username crosses the network in clear on 3478 and is journaled by eturnal; with D4 it holds no tenant label.

### Secret [R] M9

At least 32 bytes from the kernel generator, in `/var/lib/mjolnir/turn-mint/current`, `0600` root:root. The mint checks owner and mode and signs nothing on a failed check. The daemon config `/etc/mjolnir-turn/eturnal.yml` is `0640` root:`mjolnir-turn`, so a leaked config mints TURN credentials and cannot mint room tokens (a separate secret). The rotation script changes the secret list and nothing else in that YAML, and a test shows the rest byte-identical.

### Rotation [R] B4, [S] spike 2

- Overlap lasts the **longest credential life this mint can issue** plus 60 s: the larger of 3600 (`g1`) and `:relay_token_max_ttl` (3600 in `config/config.exs:258`), so 3660 s, not 660. The draft's 600 + 60 was the allocation lifetime and would drop a call up to 49 minutes early.
- A reload with a live allocation keeps it. Observed: new secret allocates, removed secret refuses a new Allocate, a held allocation stayed up and counted a packet after the removal, Refresh after removal returned 438. Malformed YAML on reload keeps 3478 listening and the old settings; on start it does not listen [S `advise-2026-11-25.txt` spike 2]. This replaces the draft's "not known".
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

The reaper [R] decision 3: a root timer about once a minute reads `eturnalctl sessions`, parses the owner and expiry from each username, and disconnects (a) sessions whose username time has passed, (b) usernames of an owner above a fixed number of allocations. Installed and removed by `deploy.sh --turn`.

Facts the reaper has to live with:

- `disconnect` takes one exact username. It cannot trim one session of a username, so an owner bound can only evict a **whole username**. With D4's owner-only usernames, an owner's same-second mints share one.
- It parses text output and can break on an eturnal upgrade; the artefact is pinned for that reason.
- It cannot run while the daemon's distribution is unreachable, which is the R-1 open item: the reaper and `eturnalctl` depend on the same answer.
- It acts at its cadence. Bound on an expired credential's existing allocation: credential life + about one reaper interval when the reaper runs. If the reaper is not running, the bound is credential life + the granted lifetime, observed 600 s on Allocate, Refresh grant unmeasured.

**OPEN F3:** the per-owner allocation number, what the reaper does at the bound beyond evicting a username, the exact cadence, and whether reaper liveness is part of "configured". The advise says "about once a minute" and "a fixed number" only.

## Rate cap [D] D5

25 Mbit/s, host-wide on the uid, knob `:turn_rate_mbit`, default 25. Cost accepted by D5: about five relayed video calls at once on the host; worst case about 270 GB a day (advise decision 5).

Mechanism, spiked [S `framework-morphie-2026-11-25.txt`]: `tc` HTB on fwmark `0x25`, set by an owner match for the uid that **excludes UDP source port 3478**. Peer rate 858.72 Mbit/s with it off, 23.99 Mbit/s with it on (20 s); an Allocate and a Refresh succeeded during the cap. cgroup v2 has no packet bandwidth controller. The exclusion is a **shaping** choice so STUN and control replies are not throttled. It is not a filter exemption and does not touch D2. The consequence goes in the limits: replies from 3478 to unauthenticated requests are not shaped.

The cap lives in the same install and remove path as the egress table. **[OPEN]** its lab observation on the production kernel (present when the unit is up, gone when removed) is owed.

## Room mint [R] B5

"Configured" is a set of facts read from root-owned files on every mint: TURN enabled, a host name, a secret that passes the owner and mode check, and the owner on the list. **Any** failure (file absent, disabled, secret missing or wrong mode, owner not listed, or room kind open) omits `ice_servers` and changes nothing else in the response or its status. A TURN fault never turns a room mint into a 503, because TURN is optional and the mint is live.

`POST /api/turn/credentials` [A] (advise L5): reads no body. Response keys `ice_servers` (URLs for `:turn_host` on UDP and TCP 3478, `username`, `credential`) and `expires_at`. `Cache-Control: no-store`. Order of refusal: the room mint's, then principal kind (operator and sites 403), then scope, then a `sub` that is not a canonical owner (403), then the owner not on the list (403 `turn_owner_not_allowed`), then TURN unavailable (503 `turn_unavailable`, with no detail that names a file).

## Open-room TURN identity (`mjolnir-rurh.10.1`)

**Held.** The room mint hands no TURN credential to an open room. Not a `c1`, not anything. `c2` is reserved, not minted. No open-room credential is issued, and nothing here silently overrides Duke's D4.

### The collision

`add-open-room-kind` (accepted design D5, `openspec/changes/add-open-room-kind/design.md:55`; boxes `tasks.md:56` and `:69`) expects the TURN task to add class `c2` with the grammar `<unix>:c2.<owner>.<room>.<participant>`, "`<room>` the display name and no tilde", so that "equal expiry, owner, room, and participant then still differ by class", and to add an equal-expiry sibling-inequality test and a delimiter/collision test. Duke's D4 makes the username `<unix>:<class>.<owner>`. The two cannot both stand. Concretely:

1. **Grammar.** D5's `c2` puts `.room.participant` in a username that D4 forbids. `c2` as D5 wrote it cannot be minted.
2. **Sibling inequality is cross-kind only.** Under D4 a protected room and an open room of one owner in one second can differ only by class (`c1` vs `c2`). Two rooms of the **same** kind, or two participants of one room, collide to a byte-identical username and credential. D5's test premise (room and participant make siblings differ) is false for same-kind siblings. Only cross-kind inequality can hold.
3. **The root cannot be a username segment.** The signed open root `t/<owner>/~open/<room>` has `/` and `~`, neither in the room alphabet nor safe next to the `.` separator. The daemon sees no root of either kind. Kind-separated accounting at the daemon is the class letter and nothing finer. The root and the room live in the mint log only.
4. **This change's old text gave an open room a `c1`.** "Room mint → `c1`" was unconditional. D5 forbids handing a `c1` username to an open room. The amended room-mint rule above (kind open → no `ice_servers`) is what closes that.
5. **The bead's wording.** `.10.1` says "implement/reconcile accepted c2 owner/room/participant encoding". That presupposes the encoding D4 removed.

### Smallest explicit separate version — proposed, not accepted [A]

Username format v1 stays `<unix>:<class>.<owner>`, and `c2` is a **class letter only**:

| Class | Meaning | Minted today |
|---|---|---|
| `c1` | protected-room call | by this change, after accept |
| `g1` | general | by this change, after accept |
| `c2` | open-room call | **no** (reserved) |

If adopted, the tests the `.10.1` bead asked for become: `c1` and `c2` usernames and credentials differ at equal expiry and owner (cross-kind inequality); two `c1` mints at equal expiry and owner are byte-equal (a test that **pins D4's consequence** so it is not "fixed" later); owner and class segments cannot contain `.`; allocations versus username expiry limits unchanged. The root is logged, not encoded.

What adopting it needs, none of it done here: Duke or the parent confirms that kind separation at TURN is class-level only; and `add-open-room-kind` D5 and its `tasks.md:56`, `:69` are amended to `c2.<owner>` by that change's owner. This pass writes only TURN documents and does not edit that change.

Other options for the parent are in `steer.md` (fork F1): let `c2` alone carry room and participant (a partial override of D4, which leaks open room names on the wire and in the journal and needs Duke's explicit word), or keep open rooms without TURN indefinitely (the current held state).

Open TURN stays held until a fresh review of this section and an explicit approval. TURN grants no MoQ rights in any case: a TURN credential is not a room token and admits nothing to the relay.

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
- Closing a live allocation at the username timestamp. The reaper does it at its cadence.
- Per-packet distinction between `c1` and `g1`.
- **The same-host WebRTC edge.** As designed, nothing on the host is reachable through TURN, the edge included. A relay-only browser therefore cannot reach an edge on this host until a later change (`mjolnir-rurh.16`) opens an exception in **both** filters. If eturnal's allow entry is per address and not per port, then from the day that exception lands the daemon filter stops protecting the host's public address, and the kernel filter is the only filter for every other UDP port on it [R] M10. That later change re-opens this contract and its advise.
- Memory under an unauthenticated flood (advise L1) and the conntrack load of one allocation sending to many ports (advise L2). The cap bounds bytes, not tuples.

## Limits

- An expired or stolen credential's existing allocation survives until the reaper's next tick (about a minute) when the reaper runs, and up to the granted lifetime when it does not.
- eturnal enforces no allocation bound and no lifetime ceiling (observed). All bounds are the reaper's.
- The rate cap is host-wide, not per owner, and does not shape replies from UDP 3478.
- Unauthenticated amplification is 1.6× (Binding) and 3.3× (Allocate).
- Overlap-range checks run at deploy only.
- `strict_expiry` stops a new Allocate and a Refresh and does not close a live allocation.
- The kernel filter has no ufw-active run, no reboot run and no broadcast proof. The lifecycle invariant has no working mechanism (R-1).

## Unverified hypotheses

Each is a claim this text relies on that no observation here supports. A fresh review should not accept them as read.

1. A drop in an `nft` base chain at priority `-150` stays final with ufw active on production. Not run.
2. The whole-uid table can coexist with a daemon that binds and answers `eturnalctl`. Refuted for the table as loaded; unresolved (R-1).
3. The 25 Mbit/s mechanism works on production's kernel and ufw. Proven on a laptop netns only.
4. The Refresh lifetime grant equals the Allocate grant (600).
5. The tarball behaves on the production host as on morphie (listeners, cookie, no third-party packet at start).
6. `RestrictAddressFamilies` can exclude `AF_INET6` without breaking the beam. Untried.
7. The DNS names resolve to `45.76.77.97` today. Duke said so and the bead records a `dig` on 2026-11-25. This amendment ran no lookup.

## Process

Same shape as the relay. `systemd/mjolnir-turn.service`, `User=mjolnir-turn`. `deploy.sh --turn` verifies the tarball hash, installs under `/usr/local/lib/mjolnir-turn/`, writes the unit, the YAML, the egress table, the cap and the reaper timer, and does not call `systemctl restart mjolnir`. Removing TURN deletes the table, the inbound rules, the cap and the timer, and does so after the process has exited. A failed enable opens nothing.

## Licensing

eturnal is Apache-2.0 and stays its own process. Host code we write (mint, scripts, unit, reaper) is AGPL-3.0-or-later like the rest of the host. No eturnal source is copied into the tree.

## Tests the implementation writes first

Each fails until the code exists. None is in the tree now: this change stops at the contract.

- `test/mjolnir/turn/mint_test.exs`: owner from `sub`, header ignored, HMAC matches the username, expired timestamp, `c1` and `g1` shape (owner only, no room, no participant), `c2` never produced, same-class same-second usernames byte-equal, secret absent or wrong mode.
- `test/mjolnir/api/turn_credentials_test.exs`: scope, wrong principal kind, owner not on the list is 403, list file absent or empty is nobody, `Cache-Control: no-store`, the log without the credential, `ice_servers` present for a listed owner on a protected room and absent for an unlisted owner, an open room, and every TURN fault, with the rest of the response unchanged.
- `test/mjolnir/turn/rules_test.exs`: the pure rule builder for the egress table (whole uid, no source-port clause, written ranges, all IPv6) and the overlap refusal.
- A reaper test over recorded `eturnalctl sessions` output: expiry, owner bound, an unparseable line.
- The kernel drop, the cap and the reboot stay lab observations with a repeatable script beside `scripts/test-relay-stop.sh`, on a host with ufw active [R] required change 2.
