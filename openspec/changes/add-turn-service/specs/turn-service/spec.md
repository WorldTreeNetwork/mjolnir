# turn-service (delta)

Capability added by `add-turn-service`. Nothing here is folded. Amended 2026-12-01 to record Duke's five decisions of 2026-11-25 (D1–D5) and to repair the 2026-11-25 advise, and again 2026-12-02 to record the parent's choices on F1–F3 and the cap after the independent architecture review `reviews/2026-12-02-architecture-10bc095f.md`. Not accepted. Source tags are in `design.md`. Bracketed `PROPOSED` and `OPEN` notes mark text that cannot be accepted until the named gate is met.

## ADDED Requirements

### Requirement: TURN is its own service and deploy.sh --turn is the only switch
The host SHALL run TURN as `mjolnir-turn`, user `mjolnir-turn`, config directory `/etc/mjolnir-turn/` mode `0755` root:root. The binary SHALL be eturnal 1.12.3 from the official glibc tarball `eturnal-1.12.3-linux-glibc-x64.tar.gz`, unmodified, and `deploy.sh --turn` SHALL refuse to install it unless its SHA-256 is `4a16e00592802777163efbfaf3c05efc1ab9e61d85b6f16cac8921e234425c8c`. `:turn_enabled` SHALL default to false and `:turn_host` SHALL default to unset. `deploy.sh --turn` SHALL be the only operation that installs, starts, stops, or removes the unit, the egress table, the inbound rules, the rate cap, the sweep service and timer, and the watchdog. With both `:turn_enabled` true and `:turn_host` a non-empty hostname it SHALL install and start. Otherwise it SHALL stop and remove them. A deploy without `--turn`, and a restart of `mjolnir`, `mjolnir-gateway`, or `mjolnir-relay`, SHALL leave the unit and its rules as they were.

The daemon SHALL listen on UDP 3478 and TCP 3478 on the public interface, and on `127.0.0.1` for its own Erlang distribution only. It SHALL NOT listen on 5349, on TCP 443, or on any IPv6 address. Relay allocations SHALL use UDP ports 61000 through 65535 only. At start the daemon SHALL send no packet to any address that is not one of its clients, shown by a capture. It SHALL load no module that opens a listener. The service user SHALL have a home outside `/home` that holds its `.erlang.cookie` readable by that user only, and a writable run and log directory.

The unit SHALL carry an empty capability set, `NoNewPrivileges`, `ProtectSystem=strict`, `PrivateTmp`, `ProtectHome`, `PrivateDevices`, memory, task and CPU limits, and an address-family restriction that excludes IPv6. The memory, task and CPU numbers and the minimal address-family list SHALL be recorded from measurement before accept. [OPEN: numbers owed]

The deploy SHALL open exactly three inbound rules: UDP 3478, TCP 3478, UDP 61000–65535. Each SHALL be added only after the unit is active and one sweep of the reaper has succeeded, and SHALL be removed before the daemon stops. `deploy.sh --turn` SHALL refuse to install when 61000–65535 overlaps `:published_port_range` or `net.ipv4.ip_local_port_range`. The reserved published-port list SHALL include 3478.

#### Scenario: TURN is off
- GIVEN `:turn_enabled` is false
- WHEN `deploy.sh --turn` runs
- THEN no `mjolnir-turn` unit is installed, nothing listens on 3478, and no table, rule or timer commented or named `mjolnir-turn` remains

#### Scenario: Another deploy does not touch TURN
- GIVEN `mjolnir-turn` is active
- WHEN a deploy runs without `--turn`
- THEN the `mjolnir-turn` process id is unchanged and its rules are unchanged

#### Scenario: A failed enable opens nothing
- GIVEN the secret file is missing or the egress table cannot be installed
- WHEN `deploy.sh --turn` runs
- THEN the unit is failed, nothing listens on 3478, and none of the three inbound rules exists

#### Scenario: The artefact is the pinned one
- GIVEN a tarball whose SHA-256 differs from the pinned value
- WHEN `deploy.sh --turn` runs
- THEN it refuses before anything is installed

#### Scenario: No packet leaves at start
- GIVEN the unit starts
- WHEN a capture of UDP 3478 and of the public interface excluding its clients runs through start
- THEN it records no packet to a third party

### Requirement: The egress filter belongs to the daemon's uid, covers all of it, and has no source-port exemption
Packets owned by the uid `mjolnir-turn` SHALL be dropped by a netfilter table of its own (`inet mjolnir_turn`, output hook, a priority that precedes ufw's chains), whatever ufw accepts. The rules SHALL apply to every protocol and SHALL NOT reference the relay port range or any source port. There SHALL be no exception for source port 3478. The table SHALL drop destinations of type local, broadcast and multicast; `0.0.0.0/8`, `10.0.0.0/8`, `100.64.0.0/10`, `127.0.0.0/8`, `169.254.0.0/16`, `172.16.0.0/12`, `192.0.0.0/24`, `192.0.2.0/24`, `192.88.99.0/24`, `192.168.0.0/16`, `198.18.0.0/15`, `198.51.100.0/24`, `203.0.113.0/24`, `224.0.0.0/4`, `240.0.0.0/4`, and broadcast; and all IPv6. Neither the unit's configuration nor the daemon's YAML SHALL be able to change the table.

There SHALL be no blanket loopback accept, no generic `ESTABLISHED` or `RELATED` accept ahead of these drops, no controller access to the host's `epmd`, and no source-port exception. The only flows that MAY be permitted are the control-only flows of the control path: a dedicated control caller uid that reads the TURN cookie and nothing else, a pinned and verified loopback daemon endpoint, and a narrowly verified reply-direction allowance for the daemon's answers on connections that the control uid opened to that endpoint. That allowance SHALL NOT admit relayed UDP to the control port, SHALL NOT relax the whole-uid destination policy for any other socket, and SHALL NOT permit a connection that the daemon originates toward a host or guest service. [PROPOSED, parent F2, 2026-12-02: the control path has not been shown to work. An isolated feasibility run with the pinned artefact is pending, and this requirement is not accepted until it passes. The earlier lab ruleset failed to start the daemon; that does not show pre-start filtering impossible.]

The table SHALL be installed before the daemon starts and SHALL exist whenever the daemon process exists: at start, restart, reboot and any reload of the table. A failure to install it SHALL fail the unit, and nothing SHALL listen on 3478. It SHALL be removed only after the process has exited. A daemon that cannot start or cannot be controlled SHALL be unavailable with the table intact. Starting the daemon on the ordinary host network without the table SHALL NOT be a fallback. A quarantine in place of pre-start installation is permitted only under a separately reviewed design with an explicit barrier over all client access.

eturnal `blacklist_peers` SHALL be `recommended` plus the host's public IPv4 address and `::ffff:0:0/96`. `recommended` is eturnal 1.12.3's list: `127.0.0.0/8`, `10.0.0.0/8`, `100.64.0.0/10`, `169.254.0.0/16`, `172.16.0.0/12`, `192.0.0.0/24`, `192.0.2.0/24`, `192.88.99.0/24`, `192.168.0.0/16`, `198.18.0.0/15`, `198.51.100.0/24`, `203.0.113.0/24`, `224.0.0.0/4`, `240.0.0.0/4`, `::1/128`, `64:ff9b::/96`, `0100::/64`, `fc00::/7`, `fe80::/10`, `ff00::/8`. eturnal also always blocks `0.0.0.0/8`, `::/128`, `2001::/32`, and `2002::/16`.

The daemon SHALL have no IPv6 relay address. An Allocate that requests an IPv6 relay address SHALL be refused. An Allocate requesting REQUESTED-TRANSPORT TCP SHALL be refused. A CONNECT request SHALL be refused.

Guests and the host are not TURN clients. Nothing in this change SHALL make a guest address or the host a permitted client.

#### Scenario: The daemon refuses a sidecar peer
- GIVEN an authenticated allocation
- WHEN the client sends CreatePermission for `10.200.0.1`
- THEN the response is 403 Forbidden and no packet to `10.200.0.1` is sent

#### Scenario: The kernel drop still holds with the daemon filter emptied
- GIVEN `blacklist_peers` does not include `10.0.0.0/8`, the daemon's relay range is eturnal's default, and ufw is active
- WHEN the client sends a payload toward `127.0.0.1`, the host's public address, `10.200.0.1`, `10.255.255.1`, a live guest address, `224.0.0.251`, and `169.254.169.254`
- THEN every capture on the target interface is empty, a public peer still receives its payload, and the drop counters rose

#### Scenario: A reply to a source in a guest range is dropped
- GIVEN a STUN request whose source address is a guest address
- WHEN the daemon answers
- THEN the reply is dropped by the table and not delivered

#### Scenario: The table cannot be installed
- GIVEN the egress table fails to load
- WHEN the unit starts
- THEN the unit is failed and nothing listens on 3478

#### Scenario: IPv6 and TCP relaying are refused
- GIVEN an authenticated client
- WHEN it sends Allocate with REQUESTED-ADDRESS-FAMILY IPv6, and when it sends Allocate with REQUESTED-TRANSPORT TCP
- THEN the answers are 440 and 442, and no IPv6 socket exists in the daemon

### Requirement: Only an owner on the operator list holds a TURN credential
The controller SHALL mint a TURN credential only for an owner whose canonical id is on an operator list kept in `/etc/mjolnir-turn/owners`. The file SHALL be read on every mint and SHALL NOT be application configuration. It SHALL be a regular file that is not a symlink, owned by root, with no group or other write bit, at most 65,536 bytes and 1,024 entries, UTF-8 with LF line ends. Each line SHALL be empty, a comment starting with `#`, or exactly one canonical owner id with no trimming. Duplicates SHALL be ignored. Any invalid line, wrong owner or mode, oversize file or read error SHALL make the whole file invalid. An invalid, missing or empty file SHALL mean no owner. The list SHALL stay in force until a TURN-specific meter is specified and Duke approves it. The closure of `mjolnir-rurh.4` SHALL NOT remove it.

#### Scenario: An unlisted owner gets nothing
- GIVEN a signed-in user with `turn:relay` whose owner is not on the list
- WHEN the user posts `/api/turn/credentials`, and when the user mints a room token
- THEN the first is 403 `turn_owner_not_allowed` and the second response has no `ice_servers` and is otherwise unchanged

#### Scenario: The list file is gone
- GIVEN the list file is absent
- WHEN any owner asks for a credential
- THEN no credential is issued

### Requirement: Credentials name the verified owner, carry no room, and expire
The controller SHALL mint a TURN REST credential: password is base64 of HMAC-SHA1 over the username, keyed by a secret from `/var/lib/mjolnir/turn-mint/current`. The secret SHALL be at least 32 bytes from the kernel generator, mode `0600`, owner root. The mint SHALL check owner and mode and SHALL sign nothing when the check fails. The username SHALL be `<unix seconds>:<class>.<owner id>` with `<class>` one of `c1` or `g1`. It SHALL NOT contain a room, a participant or a label. `<owner id>` SHALL be `Mjolnir.Deploy.Owner.mint_owner/1` of the verified `sub`. A caller-supplied owner header or body field SHALL be ignored. Mints with equal owner, class and expiry SHALL yield the same username, and with an equal signing secret the same password, whatever the room or participant.

`c1` SHALL be minted only with a protected-room mint and SHALL expire no later than that room token. `g1` SHALL be minted only by `POST /api/turn/credentials` and SHALL expire 3600 seconds after the mint. The class `c2` is reserved and SHALL NOT be minted.

The mint log line SHALL carry the sub, the owner, the class, the expiry and, for a room mint, the validated kind, the canonical root, the room and the participant. It SHALL NOT carry the secret, the password or the HMAC.

`POST /api/relay/rooms/:room/participants/:participant/token` SHALL include `ice_servers` when TURN is configured and the room kind is protected: the TURN URLs for `:turn_host` on UDP 3478 and TCP 3478, a `c1` username, and the credential. TURN is configured when, on this request, a read of root-owned files shows TURN enabled, a host name set, a secret that passes the check, the service ready, and the owner on the list. The service is ready when `/run/mjolnir-turn/ready` is a regular file owned by root with no group or other write bit, at most 256 bytes, of one line `v1 <boot_id> <sweep_start_unix_s> <sweep_start_uptime_ms> <sessions_seen> <owners_seen>`, its boot id equals the current boot id, the host monotonic uptime has advanced at most 65,000 ms since the sweep start, and the Unix time has advanced within 2 seconds of that. A larger gap SHALL count as a clock discontinuity and as not ready. Any other state SHALL omit `ice_servers` and SHALL leave the rest of the response and its status unchanged. A TURN fault SHALL NOT turn a room mint into an error.

`POST /api/turn/credentials` SHALL read no request body, SHALL require scope `turn:relay`, SHALL refuse operator and sites principals the way the room mint does, SHALL return `Cache-Control: no-store`, and SHALL mint a `g1` username. It SHALL refuse in this order: the room mint's refusals, principal kind, scope, a `sub` that is not a canonical owner (403), an owner not on the list (403 `turn_owner_not_allowed`), TURN unavailable, including not ready (503 `turn_unavailable`, naming no file). The response SHALL carry `ice_servers` and `expires_at`.

eturnal SHALL be configured with `strict_expiry: true` and every secret currently in the overlap set. A new Allocate or a Refresh with an expired username SHALL be rejected.

#### Scenario: The owner is the verified sub
- GIVEN a user principal whose `sub` maps to owner A
- WHEN the client posts `/api/turn/credentials` with a body or header naming owner B
- THEN the username contains owner A and does not contain owner B

#### Scenario: The username has no room
- GIVEN a listed owner mints a protected room mint for room `standup` and participant `alice`
- WHEN the response is read
- THEN the `c1` username is `<unix>:c1.<owner>` and contains neither `standup` nor `alice`, and the log line carries both

#### Scenario: Equal owner, class, expiry and secret are one credential
- GIVEN one owner, one expiry and one signing secret
- WHEN two `c1` credentials are minted for different rooms or participants, and a `g1` credential is minted
- THEN the two `c1` usernames and passwords are byte-equal and the `g1` username and password differ

#### Scenario: Different expiry or a rotated secret is not equal
- GIVEN two `c1` mints for one owner whose token expiries differ, and a third after a secret rotation at the same expiry as the first
- WHEN the credentials are compared
- THEN the first two usernames differ, and the third has the first's username and a different password

#### Scenario: An expired username cannot allocate or refresh
- GIVEN a username whose timestamp is in the past
- WHEN the client sends Allocate, and WHEN a client who allocated before that timestamp sends Refresh after it
- THEN both are rejected and the log does not contain the credential

#### Scenario: TURN is not configured
- GIVEN `:turn_enabled` is false, or the secret fails the mode check
- WHEN a room token is minted
- THEN the response has no `ice_servers` field and its status and other fields are as they are with TURN off

### Requirement: An open room gets no TURN credential
The room mint SHALL NOT include `ice_servers` when the room kind is open. It SHALL NOT hand a `c1` username to an open room. No other TURN username SHALL be minted for an open room. A TURN credential SHALL NOT grant any MoQ admission. The class `c2` stays reserved. This requirement SHALL stay in force until the future contract `<expiry>:c2.<owner>` passes its own pre-issuance gate in `design.md`: explicit parent adoption, an amendment of `add-open-room-kind` D5 and the `.10.1` handoff, and review.

#### Scenario: An open room mint carries no TURN
- GIVEN a listed owner, TURN configured, and the mint request `{"kind":"open"}`
- WHEN the room token is minted
- THEN the response has no `ice_servers` and no TURN username is minted

### Requirement: Rotation overlaps for the longest credential life and never changes the rest of the config
`scripts/turn-mint-secret.sh` SHALL install a new secret beside the old one and reload the daemon so that new mints and new Allocate requests accept both. A Refresh with a removed secret that returned `438 Stale Nonce` SHALL NOT be treated as a final rejection until a retry on the new nonce is observed. It SHALL drop the old secret only after the larger of 3600 seconds and `:relay_token_max_ttl`, plus 60 seconds. It SHALL change the secret list and nothing else in the YAML, and a test SHALL show the rest byte-identical. A malformed YAML SHALL be refused at reload with the old settings and listener kept, and SHALL fail the unit at start. An emergency replacement SHALL install the new secret only, restart the unit, and drop every allocation on the host.

#### Scenario: A held allocation survives rotation
- GIVEN a live allocation made with the old secret
- WHEN the script installs a new secret and reloads, and later drops the old one
- THEN the allocation is still listed, a new Allocate with the old secret is refused, and a new Allocate with the new secret succeeds

### Requirement: A sweep bounds allocations, and a watchdog fails closed
A sweep service SHALL read the daemon's session list as a dedicated control uid through the control path, parse the owner and the expiry from each username, and disconnect: every username whose time has passed, independently; and every exact username of an owner whose allocations, **summed across every username and class**, exceed 10. At exactly 10 it SHALL evict nothing. A duplicated username line SHALL count as sessions and SHALL be disconnected once. Other owners SHALL be left alone in a successful sweep. Sweeps SHALL start at most 60 seconds apart, jitter included, SHALL NOT overlap, and SHALL NOT retry without bound. The whole list, parse, disconnect and verify transaction SHALL take at most 5 seconds in total. The sweep SHALL call the control tool with argument arrays and SHALL bound the captured output. It SHALL fail on truncated output, a malformed username, a missing session total, or a snapshot whose total does not match the lines. Expiry SHALL use Unix time. Scheduling and liveness SHALL use monotonic time, and a clock discontinuity SHALL invalidate readiness until a fresh successful sweep.

Readiness SHALL be written only after a completely successful sweep, by atomic rename. A missing or stale file, a timeout, a parse failure, a failed disconnect, or a failure to verify the expiry and over-limit cleanup SHALL withdraw availability: the room mint omits `ice_servers` and the general route answers unavailable. One successful sweep SHALL precede availability.

A watchdog that is not the sweep service SHALL, within 5 seconds of a failure or of a missed deadline, remove the public inbound openings and then stop the daemon. A missed sweep SHALL be detected no later than 65 seconds after the previous successful sweep start. The watchdog SHALL keep the egress table through shutdown, SHALL work when the sweep is hung, and SHALL NOT restart the daemon into public availability automatically. Recovery SHALL need a fresh successful sweep. The proposed maximum post-expiry relay window is 70 seconds with a progressing host clock (60 until the next sweep start, 5 for cleanup, 5 for the stop). It SHALL be measured and SHALL NOT be claimed as observed.

Eviction SHALL be by whole exact username, so a sibling that shares a username is evicted with it. This is bounded detection and cleanup. It SHALL NOT be described as a quota, as fairness, or as a prevention of transient denial of service. [OPEN: the repeat count for "repeated over-limit observations fail closed host-wide" is an implementation choice bounded by "no unbounded retries".]

A host-wide rate cap SHALL apply to **all public egress of the `mjolnir-turn` uid** in one shared aggregate budget: peer-bound traffic, client-bound ChannelData and Data indications, and control replies. It SHALL have no port exemption and SHALL NOT exempt UDP source port 3478. Control replies MAY be prioritized only inside the aggregate. The number is the operator knob `:turn_rate_mbit`, default 25. The token-bucket burst is proposed at 64 KiB and SHALL be measured. The cap SHALL stay until a TURN-specific meter is specified and approved by Duke.

#### Scenario: Exactly ten allocations evicts nothing
- GIVEN an owner whose usernames across classes hold exactly 10 allocations
- WHEN the sweep runs
- THEN no username of that owner is disconnected

#### Scenario: More than ten evicts every username of the owner
- GIVEN an owner whose `c1` and `g1` usernames together hold 11 allocations
- WHEN the sweep runs
- THEN every exact username of that owner is disconnected and another owner's sessions are not

#### Scenario: An expired allocation is evicted
- GIVEN an allocation whose username time has passed
- WHEN the sweep runs
- THEN the session is disconnected and a Send on it no longer relays

#### Scenario: A failed sweep withdraws availability
- GIVEN a sweep that times out, fails to parse, or fails to verify its disconnects
- WHEN the mint next reads readiness
- THEN the room mint omits `ice_servers`, the general route is unavailable, and within 5 seconds the daemon is stopped with the egress table intact

#### Scenario: A hung sweep is caught
- GIVEN the sweep service is hung
- WHEN 65 seconds pass after the last successful sweep start
- THEN the watchdog removes the inbound openings and stops the daemon within 5 seconds

#### Scenario: The cap holds in aggregate
- GIVEN peer-bound and client-bound traffic through allocations at the same time, plus control exchanges
- WHEN the traffic runs for 20 seconds
- THEN the mean public egress of the uid is at or below 25 Mbit/s, no one-second window exceeds it by more than the burst, and an Allocate and a Refresh still complete

## Limits

- An expired or stolen credential's existing allocation relays until the next sweep evicts it, at most about 70 seconds after expiry with a progressing clock (proposed, not measured). If the sweep hangs, the watchdog stops the daemon within 5 seconds of the 65-second deadline.
- The sweep is bounded detection and cleanup, not a hard maximum and not an instant quota. Between sweeps the daemon admits allocations. A holder can exceed 10, occupy the whole relay port pool, and allocate again after eviction. Removing a mint permission does not revoke an issued credential.
- Eviction is by whole username. Siblings that share it are evicted too. There is no per-participant fairness.
- A failed sweep or verification stops the daemon for every owner on the host. If an instantaneous per-owner ceiling is required, eturnal plus external polling does not meet it.
- The daemon enforces no allocation bound and no lifetime ceiling. `strict_expiry` ends Refresh and new Allocate only.
- The cap is host-wide, not per owner, and covers all public egress of the uid. Its burst is proposed and not measured.
- An unauthenticated Binding is amplified about 1.6× and an Allocate about 3.3× (28 to 44 and 92 bytes). 1000 unauthenticated Allocates left no session. Memory under a flood is not measured. Those replies fall inside the cap.
- Mapped IPv4 and IPv6 peers on an IPv4 allocation are refused with 443 by an address-family check before the blacklist. That is a refusal and not the blacklist.
- A relayed packet's conntrack load and the packet rate are not bounded by the cap.
- A credential is a bearer token. Mints with equal owner, class, expiry and secret are one credential, and class separation is neither per-room accounting nor a peer ACL.
- The overlap-range refusal runs at deploy, not afterwards.
- The kernel filter has no recorded run with ufw active, after a reboot, or toward a live guest, and no broadcast proof. The control path under the whole-uid table has not been shown to work.
- An exception for a same-host WebRTC edge is not part of this change and, if added, re-opens this contract.
