# Relay removal, round 2: a smaller promise that is true

**Status: PROPOSED.** Design only. No product code or test changed. Production was not contacted. This replaces [round 1](proposal-2026-12-27-relay-removal.md), which [its review](reviews/2026-12-27-relay-removal-proposal-review.md) sent back (5 P0, 6 P1, 1 P2). Key change stays parked: **the removed person keeps the call key.**

Round 1 promised "confirmed means stopped" and added mechanism to support it. This round promises only what the relay's own code does and sees, and reports that. Three parts of round 1 are gone: the time comparison between a token and a removal, the relay's own copy of the list, and every word that means "stopped".

**Evidence marks.** **[read]** I read the source this round. **[run]** I ran it. **[review]** a finding of the review that I did not re-derive. **[inferred]** my conclusion. `N/` is `native/mjolnir_relay/`. `R/`, `L/`, `W/`, `J/` are `rs/{moq-relay,moq-net,moq-tokio,moq-auth}/src/` of the pinned moq `4a6f522` **with both carried patches applied** in a scratch copy (`git apply --index`, both patch hashes as in `N/carry/README.md`). I did not build that tree.

## 1. Version 1

### 1.1 The promise

> Once the running relay has loaded a removal, it refuses every new connection, on WebTransport and on Iroh, that presents a token for that participant label in that protected room. It keeps refusing until the removal ends or the owner restores the label. For each connection it already held on such a token, it ends that connection's authorization and asks the session to abort. It reports each thing it did and saw, with the time and the relay process that saw it.

It does **not** promise that anything has stopped flowing. There is no room-level "confirmed".

### 1.2 What is reported, and where each fact comes from

| Fact | Meaning | Observed by |
|---|---|---|
| `loaded` | this relay process holds list revision N, which contains this removal | the relay's own load, checked by the controller (§3.6) |
| `refused: n` | n connection attempts were refused for this removal since it was loaded | the admission decision itself |
| `cut requested` | the relay ended this session's authorization; the library aborts a session whose authorization ended (`R/connection.rs:476–478`) [read] | our call to `revoke` returning |
| WebTransport: `listed` / `not listed`, with a time | whether the relay's session table held that session id when sampled | one read of the table per report |
| Iroh: `close observed`, `closed by the relay`, `close not observed` | the session's driver finished inside 1 s; or we closed the connection ourselves and saw it closed; or neither | our own session code (§3.5) |
| `unknown` | none of the above could be established | — |

**Why WebTransport gets no "close observed" in this version** [read]. The library records the close in the session table only after `session.closed()` returns (`R/connection.rs:495–498`). The next statements wait for a report that is immediate for an in-process decider (`J/lease.rs:435–444`) and then return, which removes the table entry (`R/connection.rs:502–503`, `R/session.rs:92–100`). The stamp exists for an instant, so a reader that polls cannot see it. The other side is blind too: a lease producer that revokes sets the end state itself (`J/lease.rs:268`), so it learns nothing later. An entry also disappears on every early exit, served or not [review 2]. So "not listed" is reported as exactly that.

### 1.3 What may still happen after "cut requested"

| What | Bound |
|---|---|
| A session cut during its handshake finishes the handshake and is served until its supervisor first runs [review 2] | handshake: 30 s, the library default we do not override (`L/server.rs:89`, `W/listen.rs:558–561`, `N/src/main.rs:192–197`) [read]. After it: **unbounded, not measured** |
| WebTransport close: a close capsule is sent, then the peer gets `max(3 × RTT, 100 ms)` before a forced close (`W/quic/web/session.rs:376,446`) [read] | the wait for the capsule to be acknowledged has no timer: **unbounded, not measured** |
| The relay turns group streams it already received from the removed publisher into objects after the close (`L/session.rs:378–379`: "keeps draining group streams … after this resolves") [read] | amount: what was already buffered. Time: **unbounded, not measured** |
| Other participants read the removed person's cached media | older groups: until 30 s unread, the default we do not change (`R/cache.rs:16–22`) [read]. The latest group of each track is kept while the track is: **unbounded, not measured** |
| Other participants' existing subscriptions and players finish what they hold | **unbounded, not measured** |
| Iroh: abort, 1 s grace (`N/src/iroh_sessions.rs:27,299–302`), then our own close and 1 s to see it | 2 s to a reported outcome. A `close not observed` session: **unbounded** |
| A session admitted in the same instant as the removal appears in the table after a `not listed` sample | scheduler only: **unbounded, not measured**. It is already cut, and the next report lists it |
| The removed person decrypts what they hold or obtain elsewhere | for ever |
| They re-enter with any other valid invite | until that invite expires |

### 1.4 A later version, not designed here

"Delivery has stopped" would need: a terminal event per session from the library, carrying the session id and one of *never served*, *transport closed*, *driver finished* (a reviewed change to the carried patches); proof or a tested gate that no object from that session is accepted after the event; measured tails for the cache, existing subscriptions and late fetches, with a deadline; observation from an independent client of both directions and of announcements; and the same on Iroh.

## 2. Three things the code says that decide the design

1. **A token cannot carry an issue number.** The pinned verifier refuses any claim it does not know (`J/wire.rs:21`, `J/claims.rs:113–115`) [read]. The review's "issuer sequence" would need a library change.
2. **Closure is not observable by polling** (§1.2).
3. **The session table is fed for our listener** (`R/relay.rs:507,948–961`, `R/connection.rs:427`) [read], and `N/` does not read it today [read].

## 3. Design

### 3.1 The unit: protected root and label, every token

An entry is `(root, label, id, ends_at)`. It matches a token when the token's signed `root` equals the entry's root exactly, that root has the mint's protected shape (three segments `t/<owner>/<room>`, so never `~open`, `lib/mjolnir/relay/mint.ex:117–118`), and its publish list is exactly `["<label>/**"]` (`mint.ex:27,263`). **Issue time is not compared.** While an entry exists, the mint refuses that label in that room with `409 label_removed`. A different person gets a different label; the same person comes back by restore. This is the review's own recommendation ("make a new label the normal reassignment path") carried to its end, and it removes round 1's same-second edge, the `iat` bump and the cutoff that a repeated request could advance.

Tokens of any other shape cannot be addressed. None is issued today [review: no second signer found]. The relay counts admissions of such tokens under a root that has an entry, and the owner sees the count.

### 3.2 One ordering rule (P0-1)

> A removal covers every token whose mint raised the expiry high-water mark before the removal read it. Every other mint for that label is refused.

Two shared values in the controller: `exp_high`, an integer that only grows (`:atomics`, compare-and-swap), and the entry table (ETS). One process, `Mjolnir.Relay.Removals`, is the only writer of the table and of the list file.

- **Mint**, in the caller's process, after `now` and `exp` are fixed (`mint.ex:23–24`): (M1) raise `exp_high` to `exp`; (M2) look up `(root, label)`; if present, refuse; otherwise sign with the `now` and `exp` already fixed.
- **Removal**, in the one writer: (R1) insert the entry; (R2) read `exp_high`, set `ends_at = exp_high + 60`; then write the file. If the write fails, delete the entry and answer "not recorded".

If a mint's M2 sees no entry, its M1 came before R1 and so before R2, so the entry outlives the token. If M2 sees the entry, no token exists. An in-flight signature therefore loses to the removal: its token is matched, whenever it is delivered. [run] An exhaustive model of the six interleavings finds none where a signed token outlives its entry; the mutant "check without raising" has one and "check, then raise" has one.

| Case | Result |
|---|---|
| remove → mint → remove again, same second | the mint is refused; nothing compares seconds |
| remove → restore → mint → remove | the new entry matches the new token and ends after it |
| signing in flight during a removal | covered (M1 before R2) or refused (M2 after R1) |
| clock steps back | matching uses no clock; `exp_high` never decreases |

The mint never calls the writer process, so a slow file write cannot delay an invite. Any failure in these two steps other than the deliberate 409 is logged and the mint proceeds as today.

`exp_high` is also saved to a private file every 30 s when it grew. At start the controller uses `max(saved, now + current ceiling)`. **Deferred exposure:** a controller crash within 30 s of a mint, together with a backward clock step or a lowered ceiling across that restart, can leave a later entry ending before that one token expires. Bounded by that token's lifetime. Not detected.

### 3.3 When an entry ends (P1-7)

`ends_at` is an absolute second, fixed when the entry is made, from expiries actually signed and not from the ceiling. Changing `MJOLNIR_RELAY_TOKEN_MAX_TTL` later cannot move it. With the default ceiling and a steady clock it is at most 3660 s after the removal; one hour is only the default.

- **Relay:** an entry is live when `now < ends_at`, with the same clock reading that judges the token's `exp` (`N/src/lib.rs:134`). When an entry is not live, every token it matched is already refused as expired. The relay never deletes an entry because of the clock, so a forward jump that is later corrected brings the entry back.
- **Controller:** it drops an entry, and lets the label be minted again, only when the wall clock is past `ends_at + 120 s` **and** a monotonic timer has run the entry's whole original length since the entry was made or the controller last started. A clock jump cannot hurry it; a late drop harms nobody.
- A removal whose `ends_at` would be more than 31 days ahead is refused and changes nothing.

### 3.4 The list file and its states (P0-5, P1-6, P1-8)

`/var/lib/mjolnir/relay-removals/list.json`, written by the controller (root), read by the relay. It carries `schema`, `host` (must equal the relay's `MJOLNIR_RELAY_HOST`), `generation` (random, made once), `revision` (plus one on every write), `entries`, a digest of the entries, and the last 1024 operation records (§3.7). **The relay keeps no copy of its own**, so there is one store and no second copy to disagree with it.

**Sandboxes** [read]. The controller is root, `ProtectSystem=strict`, with `/var/lib/mjolnir` writable (`systemd/mjolnir.service:27–29`). The relay is user `mjolnir-relay`, `strict`, which makes the tree read-only but hides nothing under `/var/lib` (`systemd/mjolnir-relay.service:14–15,23–24,28–29`). `/var/lib/mjolnir` is a `StateDirectory` of `mjolnir-vmm-watch.service:12` with no mode set, so systemd keeps it `0755` [inferred]. `scripts/relay-deploy-remote.sh` creates the directory `root:mjolnir-relay 2750` beside the ones it makes at `:76–77`, and **before it replaces the binary** runs the staged binary as the relay user with `--check-removals <path>`, as it already does with `--check-keys` (`:104`). A failed traversal stops the deploy with the old relay untouched.

**Writing** (controller): exclusive new file in the same directory, mode `0640`, group from the setgid directory; write; fsync; rename; fsync the directory. Bounds: 32 entries a room, 128 an owner, 1024 in all, 256 KiB. A full list refuses the new removal and changes nothing.

**Reading** (relay), in a blocking task, never on the admission path, one load at a time (a change that arrives meanwhile is read once afterwards): open `/var/lib/mjolnir` and then the directory with `O_DIRECTORY|O_NOFOLLOW`; `fstat` each (root-owned, not writable by group or other); `openat` the file with `O_NOFOLLOW|O_NONBLOCK`; `fstat` it (regular file, root-owned, same rule, at most 256 KiB); **read once**; digest, parse and validate that one buffer; apply or reject it whole. This is not the key file's pattern, which checks by name and opens twice (`N/src/lib.rs:389–399,407–427`). Validation: schema, host, unique `(root, label)`, protected root shape, label shape, bounds, `ends_at` range, entries digest. No check detects a trusted writer naming the wrong valid room; that is tested as its own case (T5).

| The relay finds | At start | While running |
|---|---|---|
| no file | no entries, state `none`. Never called "loaded" | keeps what it holds |
| valid file, empty entries | `loaded`, 0 entries | `loaded` |
| unreadable, untrusted, damaged, too large | **no entries, everyone admitted**, state `unavailable` | keeps what it holds to each `ends_at`; records `rejected` with the reason |
| lower revision | accepts (it has nothing to compare) | rejects as `rollback` |
| same revision, other digest | — | rejects as `conflict` |
| other generation | accepts | accepts only if the file names the held generation as the one it supersedes |

Every successful load, including the first after `unavailable`, sweeps all live sessions against the list.

**Exposure, stated.** An unreadable file at relay start admits removed tokens until the file is readable (retried every second) or the tokens expire. A relay that keeps rejecting a newer file delays a restore for at most the entry's remaining life, and the owner sees `rejected`.

**Controller start.** Valid file: use it. Damaged file: move it aside, start a new generation with no entries and record `lost at T`. No file while a live relay reports a generation: the same. No file and no relay status: first provisioning. File older than the revision a live relay of the same generation reports (a restored backup): change nothing, refuse new removals and restores, show the conflict. In every case mints and rooms keep working, and `GET` shows the loss with the latest time a lost removal's tokens can still work. **Deferred exposure:** a stale backup restored while both controller and relay are stopped is not detected. It can bring back a removal that was restored, or drop a later one, in both cases until that entry's `ends_at`.

### 3.5 In the relay

Setting `MJOLNIR_RELAY_REMOVALS`, read at start: unset or `off` is today's code path exactly (`Consumer::fixed`, `N/src/lib.rs:197`), no file read, no status. `admission` refuses matching tokens and cuts nothing. `on` also cuts.

- **Token facts.** `assess` gains a variant that also returns root, label (when the publish list has the mint's shape) and `jti`, which `grant_from` drops today (`N/src/lib.rs:146–152`). Iroh gets them from the same single verification through a local adapter beside `TokenPolicy` (`N/src/lib.rs:443–471`), not by reading patterns back [review 4].
- **One short lock** holds the current list (an `Arc`, indexed by `(root, label)`) and the tickets. It is never held across an await, file I/O, the key lock or the session table.
  - *Admission:* lock; live matching entry → refuse and count; otherwise insert the ticket and call `admission.grant`, a non-blocking send (`R/auth.rs:1044–1047`); unlock.
  - *Load:* the parsed list arrives from the blocking task; lock; check generation and revision; swap; mark every matching ticket cut; unlock; then signal the marked sessions.
- **Leases.** In `on`, a session on an addressable token is admitted on the consumer of a `lease::Producer`, as `spawn_shared_web_guard` already does (`N/src/lib.rs:266–271`). Other tokens keep the fixed lease. One task per session owns the producer for the session's whole life. It calls `revoke` only when its ticket is cut; otherwise it waits for the lease to end by itself. That task depends on nothing else: a dead watcher, a failed status write or a restore cannot cancel it, because dropping a producer revokes (`J/lease.rs:294–298`). Expiry and the setup hold are untouched.
- **Records.** The cut mark is on the ticket, not derived from comparing lists, so a second revision cannot lose it. A cut ticket becomes an outcome record kept while its entry is in the list: at most 16 per entry in detail, the rest as counts. A grant whose receiver was already gone ends its lease as dropped and is forgotten.
- **Iroh.** Check and insert under the same lock straight after the policy decision (`N/src/iroh_sessions.rs:166–180`). The cut is a latch: checked again after SETUP and before the driver is first polled, and first in the `select!` of `run` (`:283–298`). `admit` keeps a clone of the connection. After the abort: driver finished within the 1 s grace → `close observed`. Otherwise close the connection ourselves and wait 1 s for it to report closed → `closed by the relay`. Otherwise `close not observed`. A timer alone never produces the first two.
- **Start order.** Load the list, then start the decider (`N/src/main.rs:237`), then write the first status, then report ready (`:280`), which is what opens the firewall rule. A list that cannot be read does not stop the start.

### 3.6 The status file and how the controller judges it (P0-5)

`/run/mjolnir-relay/removals.json`, owned by the relay, mode `0600`, replaced atomically by one writer task. It holds: schema; `process` (pid, the process start time from `/proc/self/stat`, the host boot id); mode; transports; the list state of §3.4 with generation, revision and digest; and per entry the facts of §1.2. It is rewritten on change, and once a second while a WebTransport session cut less than 35 s ago is still being sampled. The session table is read once per write.

The controller reads it as `Mjolnir.Relay.Locator` reads the locator (`lib/mjolnir/relay/locator.ex:28–45`): in a task with a time limit and a size cap, regular file only, owned by the relay user, and it never returns bytes from a file that failed validation.

**`loaded` is stated only when all of these hold at the moment of answering:**

1. the status passes validation, its schema is supported and it names both transports;
2. `/proc/<pid>/stat` shows the same start time, and the boot id matches. This is a check of the process itself, independent of the file, so a dead relay's file cannot pass;
3. list state is `loaded`, and generation, revision and digest equal the controller's current list;
4. the status contains this entry with the same id, root, label and `ends_at`;
5. the controller's own table still holds the entry and it has not ended.

Otherwise the answer is `unknown` with the reason. A stalled status writer can only show an older revision, which gives `unknown`; it cannot show a newer one. A live process that reported revision N holds N, because only a load changes what it holds and every controller write is a new revision. Session facts are dated observations by the named process. After a relay restart they are gone and are not reconstructed; the controller says that the relay restarted and that the earlier process's sessions ended with it [inferred: a dead process forwards nothing].

### 3.7 API and authority (P1-10)

```
POST   /api/relay/rooms/:room/participants/:participant/removal   Idempotency-Key: <random>
DELETE /api/relay/rooms/:room/participants/:participant/removal   If-Match: "<removal id>"
GET    /api/relay/rooms/:room/removals
```

- **Who.** A user principal with `relay:join`, presented in an `Authorization: Bearer` header. The auth plug also accepts a query parameter and a terminal cookie (`lib/mjolnir/api/auth.ex:115–131`); these routes require the header. Operator, capability and public principals are refused, as at the mint (`router.ex:261–270`). The root is built on the server from the caller's own owner id (`mint.ex:143–148`); no owner or root is read from the request. Segments follow the mint's rule (`mint.ex:6`). Protected rooms only: a body that says `kind: open` is `400`. `GET` shows the caller's own root only. All answers are `no-store`.
- **Whom.** Any label in the caller's own protected rooms, including the caller's own. The server has no record of which label is the owner's, so it cannot refuse that, and nothing here claims it does. The command shows the exact room and label and warns before it acts (§5).
- **Capability.** `POST` is accepted only when a live status (points 1 and 2 above) shows mode `admission` or `on`. Otherwise `503 removal_unavailable` and nothing is recorded. Restore and `GET` do not need the relay.
- **Retries.** A `POST` without a key is `400`. The same key from the same caller for the same target returns the first result and changes nothing, also after a restore. A `POST` for a label that already has an entry changes nothing and returns that entry; there is no cutoff to move.
- **Undo.** `DELETE` must name the removal id. An id that is not the current one is `409 stale`, so a delayed restore cannot undo a newer removal.
- **Answers.** `201` recorded and `loaded`; `200` for a repeat that changed nothing; `202` recorded, relay `unknown`; `409`, `429` (list full) and `503` mean not recorded. `wait_ms` is at most 5000 and only waits for a status; a timeout answers `202`. At most 32 requests wait at once; a further one answers `202` immediately.

Removal is a command, as minting is: `mj relay remove`, `mj relay restore`, `mj relay removals`. No identity provider appears in the relay library or in the list.

## 4. The twelve findings

| # | Finding | Answer | Where |
|---|---|---|---|
| 1 | P0 a second removal misses an issued token | **Design change.** No time comparison. An entry covers every token for the label; the mint refuses the label meanwhile; one ordering rule. Immediate reuse of a label is not offered | §3.1, §3.2 |
| 2 | P0 tickets vanish or time out before setup and closure settle | **Narrowed:** no completion is claimed, so nothing is retired by a timeout. **Design:** the cut mark lives on the ticket; records outlive the producer and the revision. The handshake window is a stated exposure | §1.3, §3.5 |
| 3 | P0 the WebTransport stamp precedes object processing | **Narrowed.** The stamp is not used and "stopped" is not said. Each tail has a bound or "not measured". "For a moment" is gone | §1.2–1.4 |
| 4 | P0 Iroh reports a timeout as stopped | **Design change.** Facts from one verification, check under the lock before setup, a latch through setup, a kept connection handle, three outcomes. A timer never gives a positive one | §3.5 |
| 5 | P0 a matching file can be a stale receipt | **Design change.** Process checked through `/proc`, five conditions, re-checked when answering, observations dated and tied to a process, no history after a restart | §3.6 |
| 6 | P1 last-good recovery reinstates a withdrawn removal | **Design change.** The relay has no copy. Missing, empty, damaged, rollback and conflict are distinct. A cold start with a bad file admits everyone and says so. **Deferred:** a stale backup restored while both are stopped | §3.4 |
| 7 | P1 expiry needs a stable ceiling and clock model | **Design change.** Absolute `ends_at` from expiries actually signed; entry and token judged on one clock reading; drop needs a monotonic timer; range check. **Deferred:** the three-fault case | §3.2, §3.3 |
| 8 | P1 atomic replace alone protects neither target nor digest | **Design change.** Pinned directory handles, no links, single read, whole-snapshot validation, preflight as the relay user before the binary is replaced, `0600` status, timed capped reader | §3.4, §3.6, T9 |
| 9 | P1 global admission can stall or lose leases | **Design change.** File work off the admission path; one short lock; the producer task depends on nothing; bounds 32 a room, 128 an owner, 1024; one load in flight; one table read per report; at most 32 requests waiting on a status | §3.2, §3.5–3.7 |
| 10 | P1 authority and replay | **Design change.** Bearer header, user, scope, server-built root, protected only; idempotency key; conditional restore; distinct HTTP answers and exit codes. Own label: warned, not prevented, and no protection is claimed | §3.7, §5 |
| 11 | P1 eight units as eight releases | **Design change.** Three production steps behind a setting and a capability check | §6 |
| 12 | P2 wording and counts overstate | **Narrowed.** Fixed text per outcome. No device count, no return deadline. "Every invite issued for the label." Restore re-enables every unexpired one | §5 |

## 5. What the owner reads

Exit codes: `0` recorded and loaded, `3` recorded but relay unknown, `1` not recorded. `<…>` is filled in. Times are local. `invite` is the start of the token's id, so one invite on several connections is visible, and it matches the controller's mint log (`mint.ex:33–35`).

**Before acting** (skipped with `--yes`):

```
Remove participant "bob" from protected room "standup"  (t/<owner>/standup)?
This blocks every invite issued for "bob" in this room, on every device that holds one,
and cuts the connections that use them. It does not change the call key.
If "bob" is your own name in this call, your own page is disconnected.
Type the participant name to confirm:
```

**Recorded and loaded** (exit 0):

```
Removed "bob" from room "standup" (removal 41).
Relay: loaded this removal at 14:03:05. It refuses new connections with any invite for "bob"
until 15:04:05, or until you restore.
Connections it held for "bob" when it loaded the removal: 2
  browser 9f2c41  invite Qk3f  cut requested 14:03:05  not in the relay's session table at 14:03:07
  native  77a0b3  invite Qk3f  cut requested 14:03:05  close observed 14:03:05
The relay did not check whether media has stopped reaching anyone.
Not covered:
  "bob" still has the call key and can decrypt anything from this call that reaches them.
  Any other valid invite, under another name or someone else's link, still lets them in.
  Media "bob" sent before the cut may still be played to others. How long was not measured.
  Another call that reuses this room name is affected too while the removal lasts.
If that matters, start a fresh call with new invites.
Undo: mj relay restore standup bob --removal 41
```

Lines that replace the ones above when they apply:

```
Connections it held for "bob" when it loaded the removal: none.
  This does not show that "bob" is not connected under another invite.
  browser 9f2c41  cut requested 14:03:05  still in the relay's session table at 14:03:10
  native  77a0b3  cut requested 14:03:05  closed by the relay 14:03:06 after 1 s without an answer
  native  77a0b3  cut requested 14:03:05  close not observed
At least one connection was still present when checked. Look again: mj relay removals standup
Connections already open are not being cut (relay mode: admission only). Each lasts until it
disconnects or its invite expires, at the latest 15:03:05.
The relay has admitted <n> connections to this room on tokens that removal cannot address.
```

**Recorded, relay unknown** (exit 3). `<reason>` is one of: `the relay is not running`, `the relay has not loaded revision 41 (it reports 40)`, `the relay rejected the list: <why>`, `the relay's status could not be read`:

```
Recorded removal 41 for "bob" in room "standup". Unknown whether it is in force: <reason>.
Unknown: whether "bob" is blocked, and whether "bob" is still connected.
Until the relay loads it, an invite for "bob" still works. The last one expires by 15:03:05.
No room was closed and nobody else is affected.
Look again: mj relay removals standup
```

**Not recorded** (exit 1). `<reason>` is one of: `the relay on this host does not support removal, or it is switched off`, `the removal list is full (32 per room)`, `the removal could not be saved`, `open rooms have no removal`, `not signed in (run mj login)`, `this account may not do this`:

```
Not removed: <reason>. Nothing changed.
```

**Already removed** (exit 0 or 3 by the relay lines that follow): `"bob" is already removed from room "standup" (removal 41, since 14:03:05). Nothing changed.`

**Restore:**

```
Restored "bob" in room "standup" (removal 41 withdrawn).
Every invite for "bob" that has not expired works again, on every device that holds one.
Relay: loaded the change at 14:10:02.
```
```
Recorded, but unknown whether it is in force: <reason>.
Until the relay loads it, invites for "bob" may still be refused, at the latest until 15:04:05.
```
```
Not restored: removal 41 is not the current removal for "bob" (current: 44). Nothing changed.
```

**`mj relay removals standup`** prints `Relay: holds list revision 41 (checked 14:05:11).` or `Relay: UNKNOWN: <reason>. The removals below are recorded and may not be in force.`, then one block per entry in the form above, or `No removals recorded for room "standup".` After a loss: `Removal records were lost at 13:50:00. Anyone removed before then may be able to connect until 14:50:00.` After a relay restart: `The relay restarted at 14:20:00. Connections from before ended with it; earlier per-connection reports are gone.`

**The mint**, for a removed label: `"bob" is removed from room "standup" until 15:04:05. Invite under a new name, or restore: mj relay restore standup bob --removal 41`.

The call page says nothing new. Remaining participants see "Waiting for this person's stream." and nothing says "removed".

## 6. Release plan

Four review units, three production steps. The carried patches, the token format and the call page do not change.

- **U1** pure code: matching, list parsing and validation, entry liveness; the `assess` variant that returns facts (new `N/src/removals.rs`, `N/src/lib.rs`).
- **U2** relay runtime behind the setting: tickets, producer leases, load and sweep, status writer, Iroh, `--check-removals` (`N/src/{lib,main,iroh_sessions,removals}.rs`, `N/tests/`).
- **U3** controller and command: new `lib/mjolnir/relay/removals.ex` started before the HTTP server (`lib/mjolnir/application.ex`, beside `Mjolnir.Relay.Quota` at `:123`), the two mint steps, routes, `native/mjolnir_client/src/{relay,main}.rs`.
- **U4** deploy script, runbook, and an amendment of the limit "There is no kick" in `openspec/specs/relay-room-auth/spec.md:110–114`, reviewed separately. C4 stays open.

| Step | What ships | Effect on production | A relay restart at this step | Rollback |
|---|---|---|---|---|
| 0 | Nothing. Gates: reconnect (part 1) live and verified; U1–U4 reviewed; T9, T11 and T12 passed in a Mjolnir VM with both real units | none | — | — |
| 1 | Relay build with the setting unset. The deploy script makes the directory and runs the preflight | One announced relay restart: every call drops once and pages reconnect. After it the relay runs today's code path | As today: all sessions end; nothing is loaded | Redeploy the pinned previous relay, one more restart. The directory stays, unused |
| 2 | Controller with the call page artifact (`--app-only`), and `mj` | API away about 4 s; VMs and calls untouched. The mint tracks `exp_high` and checks an empty table. Removal answers `503` because there is no status | Not involved | Cut back to the previous release. The list file stays; an older controller ignores it |
| 3 | `MJOLNIR_RELAY_REMOVALS=on` in `relay.env`, relay restart | Second announced restart. The status file appears and the controller starts accepting removals | All sessions end with the old process. The new one loads the list before it admits anyone. Per-connection facts from before are gone. An unreadable list admits everyone and shows `unavailable` | Set `admission` (keeps the re-entry block, stops cuts) or `off`, and restart. Before `off`, or before rolling the controller back, restore live removals or let them end: an older controller would mint a removed label that the relay refuses until `ends_at` |

Mixed builds: a new controller with an old or `off` relay answers `503` and shows existing entries as unknown. An old controller with an `on` relay cannot drop entries, and they end by themselves at `ends_at`. A tab that predates reconnect needs a manual rejoin after each restart [review 11].

## 7. Tests

Each test is first shown failing on the named mutant or on today's code. A compile failure does not count.

| # | Test | Fails on |
|---|---|---|
| T1 | **Matching**, as a table: second owner, case and prefix collisions on room and label, open room of the same name, the same invite on two connections, two invites for one label, another label, non-mint publish shapes, an ancestor root, the open HTTP routes | mutants: match on label alone; prefix match on root; accept a publish list with a second pattern |
| T2 | **Ordering** (`mix test`): a pause hook between M1 and M2 and between R1 and R2, all interleavings; remove → mint → remove with the clock frozen in one second; restore in between; clock stepped back an hour between mint and removal; 100 concurrent mints against one removal. No signed token outlives its entry | mutants "check without raising" and "check, then raise" [run: each fails in the model]; today's mint, which ignores removals |
| T3 | **Entry end**: the review's sequence (ceiling 3600 → 600 → 3600, token of second 100) keeps the entry live through 3700, and the token is refused as expired at 3700, asserted separately; equality on both sides; a forward clock jump and back; out-of-range end refused with the list unchanged | mutants: end from the current ceiling; relay deletes an ended entry; drop on the wall clock alone |
| T4 | **Admission against load**, both transports: pause before the locked lookup and after the insert, during SETUP, before the first driver poll; receiver already gone; lease revoked before the session takes it; session cap refusal; restore at the same moment. Asserted: no grant on a matching token after the load; a ticket inserted before it is marked and revoked; a second revision does not lose the mark. The barrier never waits on the other lock holder | mutants: lookup outside the lock; cut set from a list comparison |
| T5 | **No valid session is closed**: sessions come and go while the list changes between good, damaged, missing, empty and duplicate keys; watcher killed; status write failing; lock held long; both accounting modes. Asserted: zero unexpected closes, new joins succeed, traffic continues, setup hold released exactly once. Separately, a valid list naming the wrong label closes that label and nothing else | mutants: producer dropped when its ticket is removed; producer task tied to the watcher |
| T6 | **Expiry still closes** a producer-backed session through the refresh path with the producer alive; local reason and peer code checked separately | mutant: deadline handling disabled |
| T7 | **The report says only what was seen.** WebTransport: with a table stub that keeps listing the session, the record says `listed` and the command prints "still in"; with the real relay the sample equals what the table returned at that time; no WebTransport record ever carries a close field. Iroh: SETUP held, then cut, aborts before the driver runs; a forced grace miss gives `closed by the relay` only when the kept connection reports closed, otherwise `close not observed`; shutdown and expiry races | mutants: record a close when the lease is revoked (the round-3 defect); `not listed` without a sample; Iroh positive on any return |
| T8 | **List states** (relay): first provisioning against loss; explicit empty; lower revision; same revision with another digest; generation with and without the supersedes field; damaged at start admits and reports `unavailable`; damaged while running keeps the held list; the review's case (41 removes, 42 restores, relay restarts) ends with the label admitted; a session readmitted in a gap is cut by the recovery sweep; the first Iroh admission after start is filtered | mutants: decider started before the load; missing treated as loaded; lower revision accepted; a relay-side copy |
| T9 | **File handoff**, in a VM with both real units: umask 077 and 022; parent not traversable, so the preflight stops the deploy before the binary changes; link, FIFO and directory in place of the file; rename between reads; torn temporary; failed fsync; full disk leaves the list unchanged and answers "not recorded"; status mode `0600`; the controller reader against a relay-owned link and FIFO; admission latency unchanged during a slow load | mutants: two opens for parse and digest; parse under the admission lock; today's key-file pattern |
| T10 | **Controller** (`mix test`): caller rule; cookie, query, operator and capability refused; another owner's `GET` shows nothing; open and ambiguous kind; own label proceeds; replay returns the first result and does not re-remove after a restore; stale restore refused; full list and owner bound; wait cap. **Judgement fixtures**, each of which must give `unknown`: same digest from a dead process, older revision, `unavailable`, `rejected`, one transport missing, newer schema, entry absent from the status, entry restored or superseded while waiting. Exit codes and the texts of §5 as golden files | round 1's rule (revision, digest, two counters), which passes the fixtures; mutants: no operation record; unconditional delete |
| T11 | **Release rehearsal** in the VM: each step and each rollback of §6 with live entries, mixed builds and a tab that predates reconnect; state kept and `unknown` shown on downgrade | today's deploy script (no directory, no preflight); mutant: controller accepts a removal with no live status |
| T12 | **Browser**: remove mid-call with live media controls; the removed page shows its refusal state or a generic loss; the other page shows waiting; restore; a join under a fresh label; hidden and old tabs; no page says "removed" | today's relay, which keeps the session and readmits the old token |
| M1 | **Measurement, not a gate**: last object accepted from the cut publisher, last object sent on, cache tail, a late fetch, a replacement publisher on the same path, the browser's close event. Its numbers replace "not measured" in §1.3 and are the first evidence for §1.4 | — |

## 8. Reconnect

A removed participant's page is closed with the relay's "unauthorized" code, which is also what every other lease end except expiry and shutdown produces (`R/auth.rs:604–610`) [read], and its next attempts are refused at admission the way any refused token is. So the page cannot tell removal from any other refusal, and this design sends it nothing that says so. What the page shows and how often it retries belongs to the reconnect proposal, which is being revised separately and is not edited here. This design asks one thing of it: a refused page must not retry fast, and after a restore it should get back in on a later retry with the invite it already holds, provided that invite has not expired. Each refused retry adds one to `refused` for that removal, which is how the owner can see that a removed page is still trying.

## 9. Not established

- **Nothing was built or run except the ordering model.** T1–T12 are proposed. My scratch copy of the pinned source came from the cargo checkout without its git metadata, so its tree hashes are not the ones in `N/carry/README.md`; both patches applied cleanly and their file hashes match.
- **The mode of `/var/lib/mjolnir` on production** (§3.4). Expected `0755` from the unit file; the preflight is the check.
- **Which enforcement mode production runs** (`N/src/main.rs:218–228`), and whether the session table is fed on every listener path in use. T5 and T7 cover both.
- **The Iroh connection API**: I read the signatures of `close`, `closed` and `close_reason` in iroh 1.5.0 (`src/endpoint/connection.rs:943,951,985`), not their behaviour.
- **Erlang specifics**: fsync of a directory handle, and `:atomics` compare-and-swap as the grow-only step. T2 and T9 are the checks.
- **How the pinned code treats a lease revoked before the session takes it**, and that no second issuer exists: both taken from the review.
- **Every number marked "not measured" in §1.3.**
- **The two deferred exposures** in §3.2 and §3.4 are accepted, not closed.

## 10. Decisions for the owner

1. **Is this first version enough: it blocks the removed name from getting back in, cuts their connections, and tells you exactly what the relay did and saw, but it does not claim that their audio and video have provably stopped reaching people?** The honest report can read "cut requested, no longer in the relay's table" where you might want "gone". Proving "gone" needs a change inside the relay library and measurements we do not have. *Recommended: yes.* Every earlier design that promised more was sent back because the promise could be false.

2. **After you remove "bob", the name "bob" cannot be invited again in that room until the removal runs out (about an hour by default) or you restore it. Is that acceptable?** To let the same person back in you restore; to invite someone else you use a new name. In exchange, a removal can never miss an invite that was being created at the same moment, and a repeated or delayed command can never remove the wrong person. *Recommended: yes.*

3. **Turning this on restarts the relay twice, and each restart drops every live call for a few seconds. May we do both at quiet hours, announced, and only after automatic reconnect is live so pages come back by themselves?** The first restart installs the new relay with removal switched off; the second switches it on. Going back also costs one restart. *Recommended: yes, and not before reconnect is live.*
