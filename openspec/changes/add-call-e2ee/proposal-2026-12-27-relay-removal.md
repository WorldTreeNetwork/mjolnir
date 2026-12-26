# Relay removal: the owner removes a participant, with no key change

**Status: PROPOSED.** Design only. No product code, test or tracker entry changed. Nothing was run, and production was not contacted.

This is part 2 of the three-way split of the C4 work decided after [`reviews/2026-12-26-c4-rekey-r3-review.md`](reviews/2026-12-26-c4-rekey-r3-review.md) (`Q3` below). Part 1 is [`proposal-2026-12-27-reconnect.md`](proposal-2026-12-27-reconnect.md). Part 3, changing the room key during a call, is parked and not designed here.

**[read]** means I read the named source in this round. **[inferred]** means I concluded it from what I read. `N/` is `native/mjolnir_relay/`. `RS/` is the Rust tree of the pinned moq revision `4a6f522`, read from `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/rs/`.

## 1. The contract

1. **The owner names a room and a participant label.** The relay then refuses every admission token for that label in that room that was issued up to that moment, and closes every session it admitted on one.
2. **"Confirmed" means stopped.** The removal is reported `confirmed` only after the relay has observed each of those sessions closed at the transport. Until then it is `pending`. If the relay has not answered, it is `unknown`. A timeout never becomes `confirmed`.
3. **Nobody else is touched.** Other labels, other rooms, open rooms and invites issued after the removal are never matched. A missing, damaged or unreadable list stops nobody and refuses nobody (§3.3).
4. **Entries end by themselves**, when every token they could match has expired: at most the relay's maximum token lifetime, one hour by default, plus one minute.
5. **It is not a key change.** The removed person still holds the call's key. What they lose is our relay as a source of the call's encrypted media (§3.2).

## 2. What exists today

- **What identifies one issued grant.** The mint signs six claims: `root`, `publish` (one pattern, `<label>/**`), `subscribe`, `iat`, `exp` and `jti`, a random 128-bit identifier (`lib/mjolnir/relay/mint.ex:23–27,260–268,279–281`) [read]. The `jti` is the only thing unique to one grant. The controller logs it (`mint.ex:33–35`), does not return it to the caller (`mint.ex:37–46`) and keeps no record of grants. The pinned library parses it (`RS/moq-auth/src/claims.rs:141–142`); our relay drops it when it builds the grant (`N/src/lib.rs:146–152`) [read]. The call page never decodes the token (`clients/call-crypto/call/owner-token.ts:3–5`) [read].
- **A session cannot be revoked.** The production decider admits on `lease::Consumer::fixed(grant)` (`N/src/lib.rs:197`), "a lease on a grant nobody drives: it never changes and is never revoked" (`RS/moq-auth/src/lease.rs:338–340`) [read].
- **The controller has no way to tell the relay anything about a live session.** The relay has no control socket. Its only inputs after start are two files it polls or reads: the key set (`N/src/main.rs:51–54,382–410`) and its environment. Its outputs are two files in `/run/mjolnir-relay`: the applied key hash and the locator (`N/src/main.rs:55–58,82–93,179–181`), which the controller already reads (`lib/mjolnir/relay/locator.ex:6–7`) [read].
- **The sandbox.** The controller runs as root with `ProtectSystem=strict` and may write only under `/var/lib/mjolnir`, `/etc/mjolnir` and a few others (`systemd/mjolnir.service:27–29`). `/etc/mjolnir-relay`, the path round 3 proposed, is not among them (Q3 finding 5). The relay runs as user `mjolnir-relay`, also `strict`, and may write its `RuntimeDirectory` `/run/mjolnir-relay` and its `StateDirectory` (`systemd/mjolnir-relay.service:14–15,23–24,28`) [read].
- **Where "stopped" is observable.** When a lease ends, the pinned supervisor asks the session to abort and closes the lease first (`RS/moq-relay/src/connection.rs:436–441`), and only then waits for the transport: "Abort requests are executed by the driver, so observe the transport close first" (`:454–455`). After that wait it stamps the session's entry in the relay's session table as closed (`:457–459`; `RS/moq-relay/src/session.rs:80–82,483`) [read]. That table is public to the embedding program (`RS/moq-relay/src/relay.rs:501–504`) and our build registers WebTransport sessions in it (`N/carry/runtime.patch:3438`) [read as patch text]. So the end of the lease is the wrong moment to acknowledge, which is Q3 finding 1, and the closed stamp is the right one.

## 3. Design decisions

### 3.1 What a removal names

An entry is `(root, label, through)`: the protected room root `t/<owner>/<room>`, one participant label, and the second at which the removal was made. It matches a token when all three hold, all read from the token's signed claims:

- the token's `root` equals the entry's root exactly;
- the token's publish list is exactly one pattern `<label>/**` with this label, the only shape the mint issues (`mint.ex:27,263`);
- the token's `iat` is at or before `through`.

**Why not the token id, when the id is the exact identifier.** Three reasons.

- *The owner addresses a person, not a token.* A participant who refreshed their admission holds two tokens under one label. The owner's page already refuses to issue one label twice (`clients/call-crypto/call/owner-invites.ts:43`) [read]. Removing by label and time removes all of that person's tokens in one step, with nothing to look up.
- *A token id does not isolate a holder either.* An invite is a bearer link. Everyone it was forwarded to presents the same `jti`. This is the true content of Q3 finding 2, and no identifier fixes it.
- *Removal by id needs a ledger.* The controller would have to store every grant durably before returning it, which adds a new way for minting to fail, and any grant missing from the ledger could never be removed.

**What this entry fixes from round 3.** A token minted after the removal has a later `iat` and is not matched, so the label can be given to someone else at once (*reassignment*), and deleting the entry lets the old tokens work again until they expire (*reversal*). The two no longer collide (Q3 finding 2, "the newly issued grant is blocked too"). An open room has a different root (`t/<owner>/~open/<room>`, `mint.ex:117–118`) and never matches. A token whose publish list has any other shape is not addressable by label; none is issued today, and the relay counts such sessions per room in its report so the owner sees them (§5).

**The token id is still used, for reporting.** The relay keeps it per session and reports how many sessions it stopped and how many distinct grants they used, so "one invite, three devices" is visible to the owner. It also logs the ids, which ties each stopped session to the controller's mint log line.

**One edge, closed in the mint.** Time is in whole seconds. A new invite for the label minted in the same second as the removal would be caught. So the mint asks the removal list for the label's floor and uses `iat = through + 1` when needed. That is at most one second ahead, inside the five seconds the relay allows (`N/src/lib.rs:131–133`).

### 3.2 What the default mode guarantees, and what it does not

**Guaranteed once `confirmed`:** no session admitted on a matched token is open on this relay, and none will be admitted while the entry lives. So through our relay the removed label can no longer receive encrypted media, see who is announced in the room, or publish.

**Not guaranteed, stated plainly:**

- The removed person **keeps the call's key** until a key change exists. They can decrypt everything they already received, and any encrypted media of this call they obtain some other way.
- **Another valid grant still works.** A second invite under another label, or another participant's invite forwarded to them, admits them. Removal is per label.
- Media the relay had already received from them may reach the others for a moment after the stop [not established: how long the relay keeps a closed publisher's groups].
- There is one relay node (Q3 assumption A13). A second node would need the same list.

**A later strict mode would add:** the in-call key change of part 3, which is what stops decryption; optionally a per-room choice to refuse new joins while the relay cannot read its list; and removal of one exact grant by presenting the token itself, which needs no ledger because the controller can verify its own signature.

### 3.3 Why nobody valid is disconnected

1. **Matching is a pure function of signed claims** (§3.1). It is tested as a table: other label, other room, open room with the same names, later `iat`, other publish shape.
2. **The relay stops a session for one reason only:** an entry in a list it accepted matches that session's ticket. Every failure of the mechanism leaves sessions and admissions alone: file missing, file damaged, file not trusted, controller down, acknowledgement unwritable. In those cases the relay keeps its last good list and reports `coverage: degraded`. Compare the key file, where a bad file refuses new sessions (`N/src/main.rs:392–406`); the removal list deliberately does not.
3. **Bookkeeping can never end a lease.** Dropping a lease producer revokes it (`RS/moq-auth/src/lease.rs:294–298`) [read]. So a session's producer is released only after its lease has already ended. This is the one hazard the change introduces, and it has its own test (§7, T7).
4. **Expiry is unchanged.** A producer-backed lease still ends at the token's expiry, because the session side enforces it (`RS/moq-relay/src/auth.rs:548`) [read].
5. **A mistake is reversible.** The owner deletes the entry, and with part 1 the removed page returns by itself within 30 seconds.

## 4. Mechanism

### 4.1 Reaching the relay under the sandbox

Two files, following the pattern the relay already uses for keys and the locator.

| File | Written by | Read by | Path |
|---|---|---|---|
| The list | controller (root) | relay | `/var/lib/mjolnir/relay-removals/list.json`, inside the controller's `ReadWritePaths` (`systemd/mjolnir.service:29`) |
| The acknowledgement | relay | controller | `/run/mjolnir-relay/removals.json`, the relay's `RuntimeDirectory`, where the controller already reads the locator |

- `scripts/relay-deploy-remote.sh` creates the directory as `root:mjolnir-relay`, mode `2750`, beside the directories it already creates (`:76–77`). It runs as root outside both sandboxes. The setgid bit gives the file the relay's group; the controller writes it `0640`.
- The relay applies the checks it applies to the key file: directory and file owned by root, not writable by group or other (`N/src/lib.rs:407–427`).
- **Assumption to verify at deploy:** user `mjolnir-relay` can traverse `/var/lib/mjolnir`. I could not establish that directory's mode from the repository. The deploy script tests it as that user and stops with a message if it fails. Until the relay acknowledges a list, every removal reports `unknown`, so a wrong mode cannot produce a false `confirmed`. The fallback is `/var/lib/mjolnir-relay/removals`, whose parent is already `root:mjolnir-relay 0750`, plus one `ReadWritePaths` entry in the controller unit, which is installed by hand (`scripts/bootstrap-host-ubuntu.sh:1213`).
- **One writer.** A single controller process owns the list. Every change replaces the whole file: write a temporary file, fsync, rename, fsync the directory. Each file carries a revision number and the relay names the revision and the file's SHA-256 in its acknowledgement, so a stale acknowledgement is recognisable.
- **Bounds.** 64 entries a room, 1024 in all. A full list refuses the new removal and changes nothing.

### 4.2 In the relay

**Tickets.** The decider keeps one ticket per admitted session: root, label if the publish list has the mint's shape, `iat`, `jti`, and the session's request id (`admission.request.id`, "random 128-bit hex, unique per session", `RS/moq-auth/src/request.rs:20–22`; `RS/moq-relay/src/auth.rs:1019`). It admits on the consumer of a `lease::Producer` in place of `Consumer::fixed`. One small task per session owns the producer, as the test-only `spawn_shared_web_guard` already does (`N/src/lib.rs:266–271`); it ends the lease when told to, and removes the ticket when the lease has ended.

**One lock orders admission against removal.** The list and the tickets sit behind one mutex.

- *Admission:* take the lock; refuse if a live entry matches; otherwise insert the ticket and call `admission.grant(consumer)`, which is a non-blocking send (`RS/moq-relay/src/auth.rs:1044–1047`); release.
- *New list:* take the lock; replace the list; mark every matching ticket `revoked` and tell its task to end the lease; release.

So every session is either inserted before the list changed, and is revoked, or checked after it, and is refused. There is no third case. This is the ordering Q3 finding 1 asks for.

**Observing the stop.** A watcher looks up each revoked ticket's request id in the relay's session table (`relay.sessions()`, held from `N/src/main.rs:223`).

| The table shows | Ticket state |
|---|---|
| an entry with no closed stamp | `open` |
| every entry for that id stamped closed, or the entry gone after having been seen | `stopped` |
| never an entry | `unseen` |

An entry is removed only when the supervisor has returned, which is after the transport wait (`RS/moq-relay/src/connection.rs:455–461`; `RS/moq-relay/src/session.rs:92–100`). `unseen` covers the instant between the grant and the registration. Nothing waits on the network between them: `admit_paced` returns as soon as the decider answers (`RS/moq-relay/src/auth.rs:807–813`), the scoping is synchronous (`RS/moq-relay/src/cluster.rs:1566–1578`) and the registration is the next statement (`RS/moq-relay/src/connection.rs:378–388`) [read]. A ticket still `unseen` 10 seconds after its grant is counted `never_started` [inferred: its connection was abandoned before it registered, and a session that never registered was never served].

If this pairing fails its test (T8), the fallback is a reviewed change to the carried patches that hands the token's facts to the existing setup hold, which is already released only after the transport close (`N/carry/README.md`).

**The acknowledgement** is rewritten atomically whenever it changes:

```json
{ "boot": "<random per process>", "revision": 41, "sha256": "…", "coverage": "full",
  "entries": [ { "root": "t/<owner>/standup", "label": "bob", "through": 1798329600,
                 "open": 0, "unseen": 0, "stopped": 2, "never_started": 0, "grants": 1 } ],
  "unaddressable": { "t/<owner>/standup": 0 } }
```

The controller reports `confirmed` only when the revision and digest are the ones it wrote and the entry shows `open: 0` and `unseen: 0`. This binds the result to one relay process, one list and one target (Q3 finding 1).

**Iroh sessions** take the same path with our own code holding the session: a ticket after the policy decision (`N/src/iroh_sessions.rs:166–180`), a fourth arm in the `select!` of `run` beside shutdown and expiry (`:283–298`), then the existing abort and one-second grace (`:299–302`). The ticket is `stopped` when `run` returns, at which point the session's driver has been dropped [inferred: nothing is forwarded without it]. **The HTTP routes** (`/whip`, `/whep`, `/roster`) admit open rooms only (`N/src/edge.rs:749–751,1462,1840–1850`) [read], so a protected room's token cannot use them.

### 4.3 When entries end

A matched token has `iat ≤ through`, and the relay refuses any token whose lifetime exceeds its maximum (`N/src/lib.rs:120–125`) or that has expired (`:134–136`). So after `through + max_ttl` every matched token is refused anyway. The relay ignores an entry from `through + max_ttl + 60 s`, computed from its own `MJOLNIR_RELAY_TOKEN_MAX_TTL` (`N/src/main.rs:60`), so raising the limit later cannot shorten an entry. The controller removes an entry from the file two minutes after that. Controller and relay share one host clock.

### 4.4 Restart

- **Relay.** It loads the list before the decider starts (`N/src/main.rs:237`) and before it reports ready (`:280`), so no admission precedes the list. It also keeps a copy of the last list it accepted in its own state directory (`N/src/main.rs:61–64`). At start it uses the controller's file, or its copy if that file is unreadable, and reports `degraded`. All earlier sessions ended with the old process, so the first acknowledgement of the new process is exact.
- **Exposure, stated:** if both files are unreadable at start, the relay runs with an empty list and reports `degraded`. A removed token can then rejoin until the controller rewrites the file, which it does when the acknowledged digest differs from its own (checked every 30 s), or until the token expires, at most `max_ttl`.
- **Controller.** The file is its state; it reads it at start. While it is down the relay keeps enforcing and entries still end by the relay's own rule.

## 5. API

Same caller rule as the mint: a user with `relay:join`, and the room root is built on the server from the caller's own owner id, never taken from the request (`mint.ex:79–85,143–148`). Protected rooms only.

```
POST   /api/relay/rooms/:room/participants/:participant/removal   {"wait_ms": 5000}
DELETE /api/relay/rooms/:room/participants/:participant/removal
GET    /api/relay/rooms/:room/removals
```

```json
{ "room": "standup", "participant": "bob", "through": 1798329600, "ends": 1798333260,
  "relay": { "state": "confirmed", "sessions_stopped": 2, "grants": 1, "revision": 41 },
  "unaddressable_sessions": 0 }
```

- `state` is `confirmed`, `pending` (the relay has the list and refuses new admissions, but a session is not yet observed closed) or `unknown` (no acknowledgement of this revision within the wait: relay down, older build, or not reading the file). The entry is recorded in all three and `GET` shows the state later.
- A repeated `POST` raises `through` to now. `DELETE` is the undo.
- Command line: `mj relay remove <room> <participant>`, `mj relay restore <room> <participant>`, `mj relay removals <room>`. The call page has no credential for our API (`owner-token.ts:3–6`), so in this version removal is a command, as minting is.

**What people see.** The remaining participants see the removed label's stream go to "Waiting for this person's stream." with the last frame kept. Nothing says "removed". The removed page is closed with the relay's "unauthorized" code (`RS/moq-relay/src/auth.rs:604–610` maps every lease end except expiry and shutdown to it) and, with part 1, shows "The relay is not admitting this device…" and retries slowly.

## 6. Round-3 findings answered

| Finding | Answer |
|---|---|
| P0-1 acknowledgement before disconnection | §4.2: one lock orders admission and list change; `confirmed` needs the closed stamp set after the transport wait; timeout gives `pending` or `unknown`; result bound to boot, revision, digest and entry; last good list kept; `degraded` reported |
| P0-2 the key identifies a shared grant | §3.1: the unit is "this label, issued up to now", shown with session and grant counts; later mints unaffected; open rooms separate; reversal and reassignment distinct; other grant shapes counted |
| P0-3, P0-4 | Key change. Parked with part 3 |
| P1-5 no writable handoff | §4.1 |
| P1-6 reconnect | Part 1 |

## 7. Tests

A test that claims a defect is absent is first shown failing on a named mutant. A compile failure does not count.

| # | Test | Fails on |
|---|---|---|
| T1 | **Acknowledgement ordering.** The watcher reads the session table through a small interface. With a table that still shows the session open after the lease was revoked, the acknowledgement shows `open: 1` and the API says `pending`. When the table shows it closed, `stopped: 1` and `confirmed`. Then against the real relay in process: at the first acknowledgement that shows `stopped`, the real table already carries the closed stamp, and the client has seen its session end | mutant: count a ticket stopped when its lease ends. This is the round-3 defect |
| T2 | **Both sides of the race.** A test pause between token check and ticket insert. List change first: the session is refused and no ticket exists. Insert first: the session is revoked, closed and counted | mutant: check the list outside the lock |
| T3 | **Exact set**, real WebTransport: two sessions on label `bob`, one on `alice`, one `bob` in another room, one `bob` in the open room of the same name. Remove `bob`. Exactly the first two close, with "unauthorized". The others still exchange objects. A token for `bob` minted afterwards is admitted; the old one is refused | mutants: match on label only; match without `iat` |
| T4 | **Restart.** List present: an old token is refused on the very first connection. List missing: empty, `full`. List damaged: last copy used, `degraded`. Both damaged: empty, `degraded`, valid tokens admitted | mutant: start the decider before loading |
| T5 | **Entries end** at `through + max_ttl + 60 s`, and the matched token is by then refused as expired | mutant: end at `through + 60 s` |
| T6 | **Expiry still closes a session** on a producer-backed lease, with the "expired" code | mutant: the per-session task holds the session past expiry |
| T7 | **No valid session is ever closed.** Many sessions come and go while the list flaps between good, damaged, missing and empty: zero unexpected closes | mutant: drop the producer when the ticket is removed |
| T8 | **Pairing.** The request id the decider saw is the id in the session table for that session, on the tree built with the carried patches | the pairing assumption itself |
| T9 | **Iroh.** A session on a removed label is closed and reported after `run` returns | mutant: report on abort |
| T10 | **Controller** (`mix test`): caller rule and server-built root; atomic write; bounds; `confirmed`, `pending` and `unknown` from acknowledgement fixtures including a stale digest and another boot; the mint floor in the same second; pruning | one mutant per rule |
| T11 | **Sandbox**, in a Mjolnir VM with both real unit files, not on production: the controller writes the list, the relay reads it, the controller reads the acknowledgement | the controller writing to `/etc/mjolnir-relay` |
| T12 | **Browser**, with part 1's harness: remove a participant mid-call. Their page shows the refusing state, the other page shows waiting. Restore: they return with no input | — |

## 8. Changes by file, in commits

The relay goes first. With no list file it behaves as today, apart from the lease type.

| # | Commit | Files |
|---|---|---|
| B1 | Pure parts: entry, token facts, matching, list parsing with bounds and trust checks, entry end. `assess` gains a variant that also returns the facts | new `N/src/removals.rs`; `N/src/lib.rs` |
| B2 | Tickets and producer-backed leases in the WebTransport decider, with an empty list. T6, T7, T8 | `N/src/lib.rs`, `N/src/removals.rs`, new `N/tests/removal.rs` |
| B3 | List watch, apply, stop watcher, acknowledgement file, state copy, load before the decider. T1–T5 | `N/src/removals.rs`, `N/src/main.rs`, `N/tests/removal.rs` |
| B4 | Iroh tickets. T9 | `N/src/iroh_sessions.rs`, `N/tests/removal.rs` |
| B5 | Directory, the traversal check, runbook | `scripts/relay-deploy-remote.sh`, `docs/runbooks/edge-relay.md` |
| B6 | Controller list owner, acknowledgement reader, mint floor. T10 | new `lib/mjolnir/relay/removals.ex`, `lib/mjolnir/relay/mint.ex`, `lib/mjolnir/application.ex`, tests |
| B7 | Routes and commands | `lib/mjolnir/api/router.ex`, `native/mjolnir_client/src/relay.rs`, `native/mjolnir_client/src/main.rs`, `CLAUDE.md` |
| B8 | T11 and T12 records | `docs/runbooks/edge-relay.md`, `clients/call-crypto/browser/` |

No change to the carried patches, the mint's claims, the token format or the call page. A relay deploy restarts the relay and drops every call once, so part 1 should be live first. A controller deploy on production must carry the call page artifact (`docs/runbooks/call-page-rollout.md`).

**Hook for part 3.** A key change needs to know that a member was removed and whether the relay enforced it (round 3 §8, the "removed" fact with `enforced` and `until`). The removal record and its state are that input: `GET …/removals` returns `state` and `ends` per label. Nothing else here is shaped for the key change.

## 9. What I could not establish from the code

- **The mode of `/var/lib/mjolnir` on the production host** (§4.1). Checked by the deploy script; fallback named.
- **That the closed stamp means the peer can receive nothing more.** I read the comment and the order of the calls (`RS/moq-relay/src/connection.rs:454–458`), not the transport's close path.
- **The session table in our build.** I read the carried patch as text (`N/carry/runtime.patch:3438`) and did not build the patched tree. T8 is the check.
- **What the pinned code does with a lease that is already ended when the session receives it.** The grant is made under the lock so the usual case cannot occur; a revoke straight after the grant relies on the supervisor's first poll [inferred from `connection.rs:436–441`].
- **Whether dropping an Iroh session's driver closes its connection at once** or at the idle timeout.
- **How to carry token facts to the Iroh session** without verifying the token a second time. I did not read the authorization type.
- **How long the relay serves groups already received from a publisher whose session closed.**
- **Which enforcement mode production runs** (`N/src/main.rs:218–228`). The design does not depend on it.
- **No second issuer and a single relay node** are taken from Q3's assumptions A15 and A13. I re-read the mint, not every caller of the signing key.

## 10. Decisions for the owner

1. **If the relay cannot read its removal list, for example after a restart with a damaged file, should it keep letting people into calls, or refuse new joins until someone fixes it?** Keeping calls open means a person you removed could rejoin until their invite runs out, at most one hour, and the removal is reported as "not confirmed" meanwhile. *Recommended: keep letting people in, and raise an alarm.* A fault in this mechanism then cannot shut a room. Refusing can come later as a choice per room.

2. **Removing "bob" removes every device that uses Bob's invite, including anyone Bob forwarded it to, and nobody else. Is that the right unit?** The alternative is to remove one single invite by its identifier, which needs us to keep a permanent record of every invite ever issued. *Recommended: remove by name*, and show how many devices and invites were cut off so a surprise is visible. A new invite for the same name works at once.

3. **Removal will be a command the host types, as creating an invite is today, not a button in the call page. Is that acceptable for the first version?** The page has no login to our servers, so it cannot ask for a removal by itself. *Recommended: yes.* The button comes when the page gets a login through the identity provider interface described in part 1.
