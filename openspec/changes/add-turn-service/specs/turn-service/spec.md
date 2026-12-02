# turn-service (delta)

Capability added by `add-turn-service`. Nothing here is folded. Amended 2026-12-01 to record Duke's five decisions of 2026-11-25 (D1–D5) and to repair the 2026-11-25 advise, and again 2026-12-02 to record the parent's choices on F1–F3 and the cap after the independent architecture review `reviews/2026-12-02-architecture-10bc095f.md`. Not accepted. Source tags are in `design.md`. Bracketed `PROPOSED` and `OPEN` notes mark text that cannot be accepted until the named gate is met.

## ADDED Requirements

### Requirement: TURN is its own service and deploy.sh --turn is the only switch
The host SHALL run TURN as `mjolnir-turn`, user `mjolnir-turn`, config directory `/etc/mjolnir-turn/` mode `0755` root:root. The binary SHALL be eturnal 1.12.3 from the official glibc tarball `eturnal-1.12.3-linux-glibc-x64.tar.gz`, unmodified, and `deploy.sh --turn` SHALL refuse to install it unless its SHA-256 is `4a16e00592802777163efbfaf3c05efc1ab9e61d85b6f16cac8921e234425c8c`. `:turn_enabled` SHALL default to false and `:turn_host` SHALL default to unset. `deploy.sh --turn` SHALL be the only operation that installs, starts, stops, or removes the unit, the egress table, the inbound rules, the rate cap, the sweep service and timer, and the watchdog. With both `:turn_enabled` true and `:turn_host` a non-empty hostname it SHALL install and start. Otherwise it SHALL stop and remove them. A deploy without `--turn`, and a restart of `mjolnir`, `mjolnir-gateway`, or `mjolnir-relay`, SHALL leave the unit and its rules as they were.

The daemon SHALL listen on UDP 3478 and TCP 3478 on the public interface, and on `127.0.0.1` for its own Erlang distribution only. It SHALL NOT listen on 5349, on TCP 443, or on any IPv6 address. Relay allocations SHALL use UDP ports 61000 through 65535 only. At start the daemon SHALL send no packet to any address that is not one of its clients, shown by a capture. It SHALL load no module that opens a listener. The service user SHALL have a home outside `/home` that holds its `.erlang.cookie` readable by that user only, and a writable run and log directory. A dedicated control uid SHALL receive a root-provisioned protected copy of the cookie readable by that uid only. The controller SHALL NOT hold the cookie, and neither uid SHALL have any access to the mint secret or to `/etc/mjolnir-turn/eturnal.yml`. The cookie is a trusted control capability and not read-only access to sessions.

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

There SHALL be no blanket loopback accept, no generic `ESTABLISHED` or `RELATED` accept ahead of these drops, no controller access to the host's `epmd`, and no source-port exception. The only flows that MAY be permitted are the control-only flows of the control path: a dedicated control caller uid that holds the protected cookie copy and nothing else, a pinned and verified loopback daemon endpoint, and a narrowly verified reply-direction allowance for the daemon's answers on connections that the control uid opened to that endpoint. That allowance SHALL NOT admit relayed UDP to the control port, SHALL NOT relax the whole-uid destination policy for any other socket, and SHALL NOT permit a connection that the daemon originates toward a host or guest service. [PROPOSED, parent F2, 2026-12-02: the control path has not been shown to work. An isolated feasibility run with the pinned artefact is pending, and this requirement is not accepted until it passes. The earlier lab ruleset failed to start the daemon; that does not show pre-start filtering impossible.]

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
The controller SHALL mint a TURN credential only for an owner whose canonical id is on an operator list kept in `/etc/mjolnir-turn/owners`. The file SHALL be read on every mint and SHALL NOT be application configuration. It SHALL be opened without following links, and its opened descriptor SHALL be a regular file owned by root with no group or other write bit, under parent directories that are owned by root and not writable by the daemon uid, the control uid, the group or others, at most 65,536 bytes and 1,024 entries, counting every non-comment owner line **before** duplicates are removed, UTF-8 with LF line ends. Each line SHALL be empty, a comment starting with `#`, or exactly one canonical owner id with no trimming. Duplicates SHALL be ignored. Any invalid line, wrong owner or mode, oversize file or read error SHALL make the whole file invalid. An invalid, missing or empty file SHALL mean no owner. The list SHALL stay in force until a TURN-specific meter is specified and Duke approves it. The closure of `mjolnir-rurh.4` SHALL NOT remove it.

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

`POST /api/relay/rooms/:room/participants/:participant/token` SHALL include `ice_servers` when TURN is configured and the room kind is protected: the TURN URLs for `:turn_host` on UDP 3478 and TCP 3478, a `c1` username, and the credential. TURN is configured when, on this request, a read of root-owned files shows TURN enabled, a host name set, a secret that passes the check, the service ready, and the owner on the list. The service is ready when `/run/mjolnir-turn/ready` is valid and in state `READY` for the current boot and daemon activation. The file SHALL be opened without following links, its opened descriptor SHALL be a regular file owned by root with no group or other write bit under root-owned parent directories that the daemon uid, the control uid, the group and others cannot write, and at most 256 bytes. It SHALL be exactly one LF-terminated line of nine fields, `v1 <boot_id> <activation_id> <STATE> <launch_uptime_ms> <sweep_start_unix_s> <sweep_start_uptime_ms> <sessions_seen> <owners_seen>`, with a canonical lowercase UUID boot id, a 32-character lowercase hex activation id, a state word of `BOOTSTRAPPING`, `READY` or `FAILED`, and unsigned decimals of at most 15 digits. Extra lines, extra fields and any non-canonical field SHALL be invalid, as SHALL a future timestamp. Readiness age SHALL be the current `CLOCK_BOOTTIME` milliseconds minus the sweep start, and SHALL satisfy `0 <= age < 65,000`. With `f` the whole-second floor of the BOOTTIME delta since the sweep start and `u` the whole-second Unix delta since it, the clock comparison SHALL pass only when `max(0, f - 1) <= u <= f + 2`. That bound allows whole-second sampling and truncation skew on each side and keeps the proposed two-second forward allowance. It SHALL NOT be an absolute-difference test. It does not claim to detect every backward or forward step. Anything else SHALL count as not ready. A failure latch for the current activation SHALL also count as not ready. Any other state SHALL omit `ice_servers` and SHALL leave the rest of the response and its status unchanged. A TURN fault SHALL NOT turn a room mint into an error.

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

### Requirement: A sweep bounds allocations in one transaction, and a watchdog fails closed
A sweep service SHALL take one snapshot of the daemon's session list as a dedicated control uid through the control path, parse the owner and the expiry from each username, and disconnect once per **distinct** selected username: every username whose time has passed, independently; and every exact username of an owner whose allocations, **summed across every username and class**, exceed 10. At exactly 10 it SHALL evict nothing for the count, and an owner at 10 SHALL still have expired usernames evicted. A duplicated username line SHALL count as sessions and SHALL be disconnected once. It SHALL then take one fresh verification snapshot. The snapshot, the disconnects and the verification SHALL complete within 5 seconds in total. There SHALL be **no cleanup retry**.

The verification SHALL prove: no expired username remains at verification time; no session remains for any owner selected for over-limit eviction, including under a username absent from the first snapshot; and no owner in the verification snapshot has more than 10 allocations. A violation, truncated, malformed or inconsistent output, or any inability to prove these SHALL fail the host closed. The two snapshots need not be identical.

Within one daemon activation the sweep SHALL keep a set of owners previously observed over 10, of at most 1,024 owners, in a state file under the file validation rules. The second observation of the same owner in that activation SHALL fail the host closed **without a further cleanup cycle**. Overflow of the set, an unreadable, invalid or foreign-activation state file, and loss of the sweep's state SHALL fail closed. A clean sweep SHALL NOT reset the set. Only an explicit recovery into a new daemon activation SHALL reset it.

Sweeps SHALL start at most 60 seconds apart, jitter included, SHALL NOT overlap, and SHALL call the control tool with argument arrays and bounded captured output. The sweep SHALL be a foreground oneshot service that remains in its activating phase through completed verification **and** publication. It SHALL NOT fork the transaction into the background, SHALL NOT exit before publication, and SHALL NOT use `RemainAfterExit`. It SHALL set `TimeoutStartSec=5` and `TimeoutStartFailureMode=kill`, so an overdue start is killed at once and no `TimeoutStopSec` grace is added. These are documented service-manager semantics and have not been observed on a host. `OnFailure=` SHALL NOT be relied on to meet the deadline. Before each sweep is dispatched, an independent `CLOCK_BOOTTIME` watchdog deadline SHALL be armed at the sweep start plus 5 seconds. If publication has not completed by then, the failure path SHALL run and complete within an **additional 5 seconds**, without waiting for the worker's exit, for post-stop hooks, or for the publication lock. A hung or killed worker therefore fails at its own deadline even when the previous readiness file is fresh. Expiry SHALL use Unix time. Liveness SHALL use `CLOCK_BOOTTIME`.

Each daemon start SHALL create a fresh activation, and a start helper SHALL write a `BOOTSTRAPPING` record for it before the daemon launches. Readiness SHALL be invalidated before every start, restart and stop. `BOOTSTRAPPING` SHALL last at most 60 seconds from daemon launch with the inbound openings closed, and SHALL become `READY` only on the first sweep success. The readiness deadline SHALL be armed on that first success with no public-access gap before it. A missed bootstrap deadline or a failed first sweep SHALL become `FAILED`. `FAILED` SHALL be latched for the activation and SHALL withdraw availability: the room mint omits `ice_servers` and the general route answers unavailable. A worker SHALL publish readiness only under an exclusive lock, after re-reading the current activation and state and checking its deadline: only if its own activation is current, the state is not `FAILED`, no failure latch exists, and it is **not past its deadline**. An old, late or overdue worker SHALL NOT write the current file. The failure path SHALL NOT wait for that lock. It SHALL terminate the daemon's cgroup first, then create an atomic failure latch for the activation, then invalidate the readiness file if the lock allows within the budget. Before an explicit recovery starts a new activation, every old sweep and control process SHALL be quiesced: they SHALL run in the sweep unit's own cgroup, which SHALL be killed and confirmed empty, so an old in-flight control command cannot act on the new daemon. If quiescence or the integrity of the publication state cannot be proved, the service SHALL remain unavailable.

A watchdog that is not the sweep service SHALL act on absolute `CLOCK_BOOTTIME` deadlines and not on a once-a-second poll. It SHALL keep its own previous successful sample, one (Unix seconds, `CLOCK_BOOTTIME` ms) pair in state a sweep cannot write, initialized at daemon launch by a new activation. It SHALL sample at most 1 second apart, polling and scheduling jitter included, and sampling SHALL NOT lengthen any other deadline. At each sample it SHALL compare the current pair with that previous successful sample using the same clock-comparison bounds. A pass SHALL store the current pair. A failed comparison SHALL latch `FAILED` for the activation and SHALL NOT rebase; the failing pair SHALL NOT be stored. A negative Unix delta SHALL always fail. No fixed activation anchor, no cumulative total and no proportional allowance SHALL be used, and detection is limited to what a bounded sample interval can show. A watchdog that stops making progress SHALL be covered independently by `WatchdogSec=2s` and `WatchdogSignal=SIGKILL`; heartbeats SHALL attest actual deadline/sampling-loop progress at intervals no greater than 500 ms. The daemon SHALL have `BindsTo=` and `After=` dependencies on the watchdog and `TimeoutStopSec=1s`. Both units SHALL use `KillMode=control-group`, `SendSIGKILL=yes`, and no automatic restart. The failure path SHALL have no abort/core-dump grace or blocking stop/post-stop hooks. From loss of watchdog progress or watchdog death, all daemon processes and sockets SHALL be gone within five seconds total, including detection, dependency dispatch, scheduling, and final kill. No lock or worker-exit wait SHALL extend that bound. Egress protection SHALL remain, and recovery SHALL require explicit new activation. This is a configuration and measurement target, not an observed guarantee; failure SHALL block release. On a reported failure or a missed deadline it SHALL, **within 5 seconds in total, including waking, scheduling and the firewall operation**, remove the public inbound openings and terminate the daemon's cgroup so that no relay or listening socket of the daemon survives the deadline. The firewall operation SHALL have its own shorter timeout, and its error or timeout SHALL NOT delay or replace the termination. The first-sweep deadline SHALL be launch plus 60 seconds. A missed sweep SHALL be detected no later than 65 seconds after the previous successful sweep start. The watchdog SHALL keep the egress table through shutdown, SHALL work when the sweep is hung, and SHALL NOT restart the daemon automatically. Recovery SHALL be an explicit new activation. The proposed maximum post-expiry relay window is 70 seconds (60 until the next sweep start, 5 for cleanup, 5 for the stop). It is a target until measured and SHALL NOT be claimed as observed.

Eviction SHALL be by whole exact username, so a sibling that shares a username is evicted with it. This is bounded detection and cleanup. It SHALL NOT be described as a quota, as fairness, as race-free admission, or as a prevention of transient denial of service.

A host-wide rate cap SHALL apply to **all public egress of the `mjolnir-turn` uid** in one shared aggregate budget: peer-bound traffic, client-bound ChannelData and Data indications, and control replies. It SHALL have no port exemption and SHALL NOT exempt UDP source port 3478. Control replies MAY be prioritized only inside the aggregate. The number is the operator knob `:turn_rate_mbit`, default 25. The token-bucket burst is proposed at 64 KiB and SHALL be measured. The cap SHALL stay until a TURN-specific meter is specified and approved by Duke.

#### Scenario: Exactly ten allocations evicts nothing for the count
- GIVEN an owner whose usernames across classes hold exactly 10 unexpired allocations
- WHEN the sweep runs
- THEN no username of that owner is disconnected

#### Scenario: More than ten evicts every username of the owner once
- GIVEN an owner whose `c1` and `g1` usernames together hold 11 allocations
- WHEN the sweep runs
- THEN every exact username of that owner is disconnected once, the verification finds no session of that owner, and another owner's sessions are untouched

#### Scenario: A new username for an evicted owner fails verification
- GIVEN an owner selected for eviction who allocates under a new username before the verification snapshot
- WHEN the verification snapshot is read
- THEN the host fails closed and no second cleanup cycle runs

#### Scenario: A second over-limit observation fails closed
- GIVEN an owner evicted and verified in an earlier sweep of this activation, and later sweeps that were clean
- WHEN the same owner is observed over 10 again in the same activation
- THEN the host fails closed without a cleanup cycle, and the set was not reset by the clean sweeps

#### Scenario: State loss or overflow fails closed
- GIVEN the over-limit set file is unreadable, invalid, from another activation, or would exceed 1,024 owners
- WHEN the sweep runs
- THEN the host fails closed

#### Scenario: An expired allocation is evicted
- GIVEN an allocation whose username time has passed
- WHEN the sweep runs
- THEN the session is disconnected and a Send on it no longer relays

#### Scenario: A hung sweep is caught at its own deadline
- GIVEN a sweep worker that hangs while the previous readiness file is still fresh
- WHEN its 5-second transaction deadline passes
- THEN the service manager fails it, readiness is invalidated and `FAILED` is latched, and the daemon is stopped within 5 seconds with the egress table intact

#### Scenario: Bootstrap does not kill a slow start
- GIVEN a daemon that takes 35 seconds to bind and whose first sweep then succeeds within 5 seconds
- WHEN the activation begins and the daemon launches
- THEN the state is `BOOTSTRAPPING` with the inbound openings closed, it becomes `READY` on the first success, and the watchdog does not stop it

#### Scenario: A missed bootstrap deadline fails
- GIVEN a daemon that has not produced a successful first sweep 60 seconds after launch
- WHEN the deadline passes
- THEN `FAILED` is latched and the daemon is stopped within 5 seconds

#### Scenario: A late worker cannot restore readiness
- GIVEN a sweep worker from a previous activation, or one that reported failure, that finishes successfully after the activation changed or failed
- WHEN it tries to publish readiness
- THEN nothing is written

#### Scenario: A firewall failure does not delay the stop
- GIVEN removal of the inbound openings errors or hangs
- WHEN the watchdog acts
- THEN the daemon's cgroup is terminated and no relay or listening socket survives the 5-second deadline

#### Scenario: A backward wall-clock step of 20 seconds is not ready
- GIVEN a sweep recorded at Unix 1000, a BOOTTIME delta of 30 seconds, and a wall clock that has stepped back 20 seconds and now reads 1010
- WHEN the mint checks readiness
- THEN the Unix delta is 10, the lower bound is `max(0, 30 - 1) = 29`, and the service is not ready

#### Scenario: A backward step is caught by the watchdog even if the sweep rebases
- GIVEN a sweep at Unix 1000, a BOOTTIME delta of 30 seconds, a wall clock that has stepped back 20 seconds to 1010, and a later sweep that publishes a fresh sweep pair at 1010
- WHEN the watchdog takes its next sample
- THEN it compares the current pair with its own previous successful sample, finds a negative Unix delta, latches `FAILED`, never rebases, and stops the daemon, although the mint would have accepted the rebased sweep pair

#### Scenario: Slow slew does not accumulate into a false failure
- GIVEN a wall clock slewing at 500 ppm for hours
- WHEN the watchdog samples once a second against its previous successful sample
- THEN every comparison passes and no `FAILED` is latched

#### Scenario: The watchdog stops making progress
- GIVEN a watchdog that hangs or is killed
- WHEN the service manager's watchdog timeout or the unit failure occurs
- THEN the daemon cgroup and every listening/relay socket are gone within five seconds total from loss of watchdog progress or death, without waiting for a lock, worker, abort grace or hook
- AND egress protection stays installed and recovery requires a new explicit activation

#### Scenario: A hung worker holding the publication lock does not delay the stop
- GIVEN a worker that holds the publication lock and hangs
- WHEN its sweep start plus 5 seconds passes
- THEN the failure path terminates the daemon's cgroup within an additional 5 seconds without waiting for the lock, the worker's exit, or post-stop hooks, and the mint sees the failure latch as not ready

#### Scenario: An overdue worker cannot publish
- GIVEN a worker that finishes verification after its deadline
- WHEN it takes the lock to publish
- THEN it finds itself overdue and writes nothing

#### Scenario: Recovery quiesces old processes
- GIVEN an old sweep or control process still running when explicit recovery begins
- WHEN the new activation is prepared
- THEN the old processes' cgroup is killed and confirmed empty first, and if that cannot be proved the service stays unavailable

#### Scenario: The cap holds in aggregate
- GIVEN peer-bound and client-bound traffic through allocations at the same time, plus control exchanges
- WHEN the traffic runs for 20 seconds
- THEN the mean public egress of the uid is at or below 25 Mbit/s, no one-second window exceeds it by more than the burst, and an Allocate and a Refresh still complete

## Limits

- An expired or stolen credential's existing allocation relays until the next sweep evicts it, at most about 70 seconds after expiry with a progressing clock (proposed, not measured). If the sweep hangs, the watchdog stops the daemon within 5 seconds of the 65-second deadline.
- The sweep is bounded detection and cleanup, not a hard maximum and not an instant quota. Between sweeps the daemon admits allocations. A holder can exceed 10, occupy the whole relay port pool, and allocate again after eviction. Removing a mint permission does not revoke an issued credential.
- Eviction is by whole username. Siblings that share it are evicted too. There is no per-participant fairness.
- A failed sweep or verification, and a second over-limit observation of one owner in one activation, stop the daemon for every owner on the host. A single owner can therefore cause a host-wide stop. If an instantaneous per-owner ceiling is required, eturnal plus external polling does not meet it.
- One clean verification snapshot does not prevent a later Allocate. No race-free admission is claimed, and the failure race is not retried until it disappears.
- The 70-second window (which holds only for a progressing host clock) and the 60-second bootstrap bound are targets and proposals until measured.
- The clock comparison bounds wall-clock progress against `CLOCK_BOOTTIME` on both sides within whole-second quantization. It does not detect every step: one that leaves the Unix delta inside the window passes. The watchdog compares against its own previous successful sample, so ordinary NTP slew does not accumulate. Detection is limited to a bounded sample interval: a negative Unix delta always fails, a step inside the window passes, slow drift is not detected, and there is no cumulative or proportional allowance.
- The service-manager timeout semantics are documented behavior and have not been observed on a host.
- The daemon enforces no allocation bound and no lifetime ceiling. `strict_expiry` ends Refresh and new Allocate only.
- The cap is host-wide, not per owner, and covers all public egress of the uid. Its burst is proposed and not measured.
- An unauthenticated Binding is amplified about 1.6× and an Allocate about 3.3× (28 to 44 and 92 bytes). 1000 unauthenticated Allocates left no session. Memory under a flood is not measured. Those replies fall inside the cap.
- Mapped IPv4 and IPv6 peers on an IPv4 allocation are refused with 443 by an address-family check before the blacklist. That is a refusal and not the blacklist.
- A relayed packet's conntrack load and the packet rate are not bounded by the cap.
- A credential is a bearer token. Mints with equal owner, class, expiry and secret are one credential, and class separation is neither per-room accounting nor a peer ACL.
- The overlap-range refusal runs at deploy, not afterwards.
- The kernel filter has no recorded run with ufw active, after a reboot, or toward a live guest, and no broadcast proof. The control path under the whole-uid table has not been shown to work.
- An exception for a same-host WebRTC edge is not part of this change and, if added, re-opens this contract.
