# Automatic reconnect in the call page

**Status: PROPOSED.** Design only. No product code, test or tracker entry changed. Nothing was run: no test, no build, no browser, no relay.

This is part 1 of the three-way split of the C4 work decided after [`reviews/2026-12-26-c4-rekey-r3-review.md`](reviews/2026-12-26-c4-rekey-r3-review.md) (finding 6: "Reconnect and refusal are not automatic today"). Part 2 is [`proposal-2026-12-27-relay-removal.md`](proposal-2026-12-27-relay-removal.md). Part 3, changing the room key during a call, is parked until parts 1 and 2 run in production and is not designed here.

## How to read the evidence

- **[read]** I read the named source in this round. **[inferred]** I concluded it from what I read. Nothing is marked [run].
- `C/` is `clients/call-crypto/`. `S` is `specs/call-e2ee/spec.md` in this change. `JS/` and `RS/` are the JavaScript and Rust trees of the pinned moq revision `4a6f522`, read from `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/`. `Q3` is the round-3 review.
- "Owner" below means the person who started the call. "Duke" means the project owner who decides.

## 1. Summary

- **A page that loses the relay reconnects by itself**, with a delay that grows to 15 s, for as long as its admission token is valid. It keeps its keys, its camera and microphone, and its publishing identity, so the others see the same participant come back, with no second invite and no click.
- **The same loop covers the first join.** Today a first join whose dial fails leaves a "Reconnect" button that does nothing (§2, G2), and the only way out for the owner is Leave, which destroys the call key.
- **Readers stop probing while the page is offline.** Today they keep trying against a dead connection and can come back up to 60 s late (§2, G3).
- **A reload stays manual.** Making it automatic means storing the call key and the token in the browser, which the accepted spec forbids for reasons that still hold (§3.8).
- **When the token has run out, the page says so and says who can fix it.** The owner pastes a fresh admission and the call resumes. A guest cannot mint, so the guest is told to ask the owner for a new invite.
- **The call library gets one small interface for "where admission comes from"**, so that an IdentiKey login can later renew admission without a paste, and nothing about IdentiKey is written into the library.

## 2. What happens today

**What a page holds, and whether a lost connection destroys it.** "Kept" means it stays in page memory with the page open.

| Thing | Where | After the transport drops |
|---|---|---|
| Room key (guest: non-extractable handle) | `C/call/credential.ts:57–67,72–84`; passed in at `C/page/call-session.ts:27,100` [read] | Kept |
| Room key (owner: raw bytes in a closure) | `C/call/credential.ts:97–123`; `ctx.owner` at `C/page/app.ts:35` [read] | Kept. Destroyed only by Leave or call end (`C/page/app.ts:355`) |
| Admission token, its expiry, the call's end time | `C/call/admission.ts:17–60` [read] | Kept. Read again at every dial (`C/call/session.ts:187–188,311`; `C/page/call-session.ts:185`) |
| Invite material (root, label, owner id, room) | `ctx.guest` (`C/page/app.ts:41,61`); `ctx.ownerMint` [read] | Kept. The invite text itself is not held by the application after bootstrap (`C/call/bootstrap.ts:49–58,74–79`) |
| Publisher generation (the epoch in `<label>/<opaque>/<epoch>`), its encrypting bridge and its nonce state | `C/page/ports.ts:294–337`; owned by `#pubLife` under the session root (`C/call/session.ts:237–240,523–547`) [read] | Kept. The bridge writes into a local origin that no connection owns (`C/page/call-session.ts:101`) |
| Camera, microphone, encoders | child lifetimes of `#pubLife` (`C/call/session.ts:611–613,710`) [read] | Kept and still capturing |
| One reader per remote label: accepted epoch, group and frame marks, the decrypted mirror, the player and canvas | `#readers` under the session root (`C/call/session.ts:243,487–498`); epoch state survives the end of a read session (`C/bridge.ts:1261–1268`) [read] | Kept |
| The connection: transport, its consume origin, the announcement stream, the map of active announcements | `conn.life` (`C/call/session.ts:320–323,419`) [read] | **Lost.** `#conn` becomes undefined and the state is `reconnect_failed` (`C/call/session.ts:324–331`) |
| Each reader's open subscriptions | [inferred from `C/bridge.ts:1252–1259`] | **Lost.** The accepted read session ends; marks and mirrors stay |
| Why the transport closed | `Transport.closed` is `PromiseLike<unknown>` and its value is discarded (`C/call/session.ts:69,324`) [read] | **Never known.** The pin does carry the relay's close code to the application (`JS/net/src/error.ts:577–581`, `JS/net/src/lite/connection.ts:238–242`) [read] |

So an in-page reconnect needs nothing that the page does not already hold. What is missing is someone to dial again.

**Gaps.**

- **G1. Nothing dials again.** After a drop the page shows "Lost the connection to the relay." (`C/page/copy.ts:22`) and waits for a click on a button (`C/page/app.ts:213,281`) [read].
- **G2. A failed first join is a dead end.** `reconnect()` returns the pending join, or `false` when there is none (`C/call/session.ts:390`). A join whose dial failed clears itself (`C/call/session.ts:352–355,365–369`), and nothing in the call view calls `join()` again (`C/page/app.ts:285` is the only call) [read]. So the button does nothing. The owner's only exit is Leave, which zeroes the room key and forgets the issued invites (`C/page/app.ts:348–356`) [read]. A join that connected but could not start publishing has the same shape: the comment says "a later join() retries publishing" (`C/call/session.ts:378–380`) and nothing calls it.
- **G3. Readers probe a dead connection.** The reader policy says: "When the reader's own session drops, withdraw every announcement and `reconcile` the active set on reconnect, so nothing is probed during the outage" (`C/reader-policy.ts:450–452`) [read]. The session core does not withdraw anything on a drop (`C/call/session.ts:324–331`) [read]. With no connection the reader's connector resolves `undefined` (`C/page/ports.ts:240–243`), which the bridge reports as a probe that ended early (`C/bridge.ts:729–734`), which backs that epoch off by 3 s doubling to 60 s (`C/reader-policy.ts:386–393,536–542`) and spends one of twelve probes a minute (`C/reader-policy.ts:574–576,599`) [read]. A later announcement of the same epoch does not clear that delay (`C/reader-policy.ts:425–431`) [read]. [inferred] After an outage of half a minute, a peer can stay on "Waiting for this person's stream." for up to another minute after the connection is back.
- **G4. Token expiry ends the owner's call from the page side.** The page counts down on its own clock and calls `endCall` at zero (`C/page/app.ts:15,288–301`). For the owner the deadline is the current token's expiry (`C/call/admission.ts:49–52`), and `endCall` destroys the key (`C/page/app.ts:355`) [read]. An owner who refreshes one second late has lost the call.
- **G5. The page cannot tell "removed" or "expired" from "network gone"**, because the close reason is thrown away (table above).

## 3. Design

### 3.1 One loop owns the connection

`CallSession` in `C/call/session.ts` gains a single supervising loop, started by `join()` and stopped by `leave()`. It is the only caller of `#dial`. Its job, repeated until Leave:

1. **Is admission usable?** Ask the admission provider (§3.9). If not, enter an admission state (§3.5) and wait for the provider to announce a change. No dialing.
2. **Dial**, each configured relay in order as today (`C/call/session.ts:305–336`), with a time limit of `DIAL_TIMEOUT_MS` per relay. A dial that answers after its limit is closed and ignored, the same way a dial that answers after Leave is today (`C/call/session.ts:316–319`).
3. **On success: install the connection** (`#install`, unchanged), then run the resume steps of §3.3. State `connected`.
4. **Wait** for that connection to close, or for Leave. Record why it closed (§3.4).
5. **On close:** withdraw all announcements from the readers (§3.3), choose the next delay from the cause (§3.2), wait, go to 1.

The existing rules stay: every await is followed by a lifetime check, `leave()` is irreversible, and a late result never revives a closed session (`C/call/session.ts:7–10`, `C/call/lifetime.ts`). The loop's waits use the injected `ports.timers` (`C/call/session.ts:163`) and an injected random source, so node tests drive them without real time.

`join()` resolves at the same boundary as today: connected and publisher ready (`C/call/session.ts:38–40`). The difference is that a failed dial no longer resolves it `false` and stops. It stays pending while the loop retries, and resolves `false` only on Leave, call end, or a cause that cannot improve (§3.4).

The manual button stays and changes meaning to "try now": it ends the current wait. While a healthy connection exists it keeps today's make-before-break behaviour, including `reconnect_kept` (`C/call/session.ts:397–413`).

### 3.2 Schedule

| Name | Value | Meaning |
|---|---|---|
| `RETRY_BASE_MS` | 500 | First delay after a loss. |
| `RETRY_MAX_MS` | 15 000 | Ceiling. The delay doubles up to it. |
| Jitter | each wait is a random value between half the delay and the whole delay | So that every page in a room does not hit a restarted relay in the same instant. |
| `DIAL_TIMEOUT_MS` | 10 000 | Per relay address. |
| `STABLE_MS` | 30 000 | A connection that lasted this long resets the delay to `RETRY_BASE_MS`. A connection that drops sooner does not, so a link that connects and dies at once cannot spin. |
| `REFUSED_RETRY_MS` | 30 000 | Fixed delay after the relay said "unauthorized" (§3.4). |
| `EXPIRY_GRACE_S` | 120 | How far past the token's expiry, on the page's own clock, the loop still dials. Covers a page clock that runs fast. |

There is no attempt limit. The loop ends only on Leave, on call end, or on a cause that cannot improve.

Two hints end a wait early: the browser's `online` event, and the tab becoming visible. Browsers slow timers in hidden tabs, so a hidden page may reconnect late; the visible hint makes it immediate when the person looks. Both reach the core through one new port, `wake(fn)`, so the core still touches no browser API.

### 3.3 What "resume" means

**Publishing.** Nothing is restarted. The publisher's generation, its bridge and the captures are untouched by a drop (§2). Every dial attaches the same local relay-side origin (`C/page/call-session.ts:144–150`), so the new connection announces the same path with the same epoch [inferred]. This is what the accepted spec allows: "A live reconnect MAY retain the generation only with its original nonce/claim state intact" (S:151) [read].

After installing a connection the loop also runs **ensure-publisher**: if the session holds no publisher and was not superseded by another device, start one (`#startPublishing`, unchanged) and then restore camera and microphone to the person's last choice. This closes the second half of G2. It needs the session to remember that choice, which it does not today. Screen sharing is not restored: the browser requires a fresh click for it. A publisher that was superseded (`C/call/session.ts:568–577`) is never restarted by the loop; `resume()` stays an explicit action, as the spec requires (S:22, "Resuming on that device by explicit user action").

**Subscribing.** Two rules, the first new:

1. **On loss, withdraw.** For every reader and for the self reader, withdraw every path the lost connection had announced as active. This is what `C/reader-policy.ts:450–452` asks for. Withdrawn candidates are not probed, so the outage spends no probe budget and builds no backoff.
2. **On the new connection, reconcile.** Unchanged: once the new announcement stream reports its initial set complete, every reader gets the complete active set (`C/call/session.ts:457–469`), as the spec requires after a reconnect (S:141).

[inferred] With both rules a reader re-accepts the same epoch on the new connection and keeps its marks and mirror, because re-acceptance of the same epoch keeps them (S:24; `C/reader-policy.ts:511–518`). One existing delay remains and is not changed here: if a reader's accepted session ended twice in a row within 10 s of starting, the policy waits 3 s, doubling to 60 s, before trying that epoch again (`C/reader-policy.ts:520–531`). On a link that flaps every few seconds a peer can therefore show "waiting" for up to a minute after the last reconnect.

### 3.4 Why it ended

The adapter (`C/page/call-session.ts`) turns the pin's close value into one of six codes. The core never sees an error object, a message or a URL, as today (`C/call/session.ts:29`). The relay's free-text close reason is never read: it can contain paths.

| Cause | From | What the loop does | State shown |
|---|---|---|---|
| `lost` | No close code, a transport error, a dial that failed or timed out | Retry on the schedule | `reconnecting` |
| `restarting` | The relay said it is going away (`RS/moq-relay/src/auth.rs:604–610` maps shutdown to that) [read] | Retry at `RETRY_BASE_MS` with jitter | `reconnecting` |
| `expired` | Close code `Expired` 0x18 (`JS/net/src/error.ts:40–41`) [read] | No dial. Go to §3.5 | `admission_expired` or `call_ended` |
| `refused` | Close code `Unauthorized` 0x2 or `MalformedAuthToken` 0x16 [read] | Retry every `REFUSED_RETRY_MS` | `relay_refusing` |
| `busy` | Close code `TooManyRequests` 0x7 [read] | Retry on the schedule, starting at 5 s | `reconnecting` |
| `incompatible` | Close code `Version` 0x15, or the browser has no WebTransport | Stop. Only a reload with a current page can help | `transport_api_missing` (existing), or new `page_outdated` |

Why `refused` still retries. "Unauthorized" has several causes on the relay: a bad token, a removed participant (part 2), and unrelated refusals (Q3 finding 6 lists them). The page cannot know which. A retry every 30 s costs one refused handshake, ends by itself when the token expires, and is what brings a participant back without a click when the owner undoes a removal made by mistake. The text does not claim to know the cause. Once a session has been closed with `refused`, the loop keeps the 30 s interval and the `relay_refusing` state through later failed dials, until a dial succeeds. Without that rule the next failed dial would count as `lost` (next paragraph) and the page would fall back to the fast schedule.

Why a failed **dial** is always `lost`. [inferred, not established] A browser does not show page script the HTTP status of a refused WebTransport handshake, so a refusal at dial time looks like a network failure. The design does not depend on telling them apart: the loop keeps trying on the normal schedule, and the token's expiry (§3.5) is what stops it. The cost is that a removed participant who was offline at the moment of removal sees "Reconnecting…" where "the relay is not admitting this device" would be more exact, until their token runs out.

### 3.5 When the token has run out

Admission is usable while the page's clock is before the token's expiry plus `EXPIRY_GRACE_S`, and the relay has not closed a session with `expired` for this same token. The relay is the authority on expiry (`native/mjolnir_relay/src/lib.rs:134–136`) [read]; the page's clock only decides when to stop trying.

**Owner.** The owner can mint (`lib/mjolnir/relay/mint.ex:79–85,143–148`) [read]. The page enters `admission_expired` and shows the mint command it already shows at setup (`C/page/copy.ts:86`) above the existing refresh box (`C/page/app.ts:303–340`). The key, the issued-invite list, the readers and the publisher are kept. When the owner pastes a valid admission the provider announces a change and the loop dials at once. This replaces G4's "end the call and destroy the key at zero" for the owner only, and it is decision 1 below. Recommended bound: the page waits 30 minutes in this state and then ends the call as it does today.

**Guest.** A guest cannot mint, and the accepted rule is that a guest's call ends at the expiry of the first admitted token and no later paste moves it (`C/call/admission.ts:3–5,49–52,72–73`; Duke's answer 6, `amendment-2026-12-06-h264-c3.md:172–176`) [read]. That rule is kept. Two cases:

- *The call's end time has passed.* Today's `call_ended`, with honest text: "This invite has run out. Ask the host for a new invite link to come back." The shortest path back is: the owner runs the mint command for a label and sends the new link; the guest opens it and presses Join. Nothing shorter is possible while only the owner can mint and the end time is fixed. Decision 3 asks whether to relax that.
- *The current token expired before the call's end time.* This happens when a guest pasted a refreshed token with a shorter life (`C/call/admission.ts:39–47`; Q3 finding 6). The page enters `admission_expired` with: "This device's admission has run out. Ask the host for a fresh invite and paste it below." The existing refresh box accepts it when it carries the same call key (`C/page/app.ts:319–333`), and the loop dials at once. Keys and media are kept meanwhile.

A page clock that runs **fast** still ends a guest's call early, as today (`C/page/app.ts:15,297`; Q3 finding 6). The page has no trusted time source: it never decodes the token (`C/call/owner-token.ts:3–5`) and makes no request to our servers. This design does not fix that and says so. A page clock that runs **slow** is handled: the relay closes the session with `expired` and the page acts on it.

### 3.6 What the other side sees

Nothing new is sent. When a participant's connection drops, the relay withdraws their announcement and the others' subscriptions to them end. Each other page's reader for that label reports that nothing is accepted, and the page shows the existing per-person state `unavailable_retryable`, "Waiting for this person's stream." (`C/page/app.ts:242–248`, `C/page/copy.ts:28`) [read]. The last video frame stays on the tile. When the participant's page reconnects it announces the same path, the others' readers accept the same epoch again, and playback continues. The other side already recovers without a click today; this proposal only removes the click on the side that dropped.

The per-person display is being rebuilt in separate work (known gap 3 of [`proposal-2026-12-26-subscription-fix.md`](proposal-2026-12-26-subscription-fix.md): the page shows no waiting or failed track). The one thing this proposal asks of it: distinguish "this person was playing and their announcement is gone" (they dropped, and are probably reconnecting) from "never seen" and from "a track failed". The reader already has what is needed to tell these apart: an accepted mark and no active announcement. No change to the reader policy is proposed here.

### 3.7 A reconnect is not a second join

The two are told apart by the epoch in the announced path, which is authenticated, not by anything the relay says.

- **A page that reconnects keeps its generation**, so it announces the same `<label>/<opaque>/<epoch>` (§3.3). To every reader this is the instance they already accepted.
- **A second tab or device with the same invite mints a new generation**, whose epoch is greater (`C/page/ports.ts:298`; S:49–53) [read]. Readers move to it, and the older page's own self reader sees an authenticated greater epoch and stops publishing (`C/call/session.ts:20–27,568–577`) [read].

The reconnecting page will see its own announcement on the new connection. It is ignored, because the self reader is fed only epochs greater than the page's own (`C/call/session.ts:476–478`) [read]. So a page never supersedes itself by reconnecting. A page that was superseded before the drop reconnects for watching only and stays superseded (§3.3).

### 3.8 What must not survive, and why a reload stays manual

**In memory**, nothing new is held, and nothing is held longer, with one exception: under decision 1 the owner's page keeps the room key for up to 30 minutes past the owner's token expiry instead of destroying it at that second. The key was never tied to the token: the accepted lifetime of the key is "until rekey or call-end" (`design.md:71`) [read]. Leave and call end destroy everything exactly as today (`C/page/app.ts:348–363`).

The loop adds two things that must be kept out of reach: the dial URL carries the token in its query (`C/call/relay-config.ts:34–38`), and a close reason can carry paths. Neither is stored, logged or shown. Causes are the six codes of §3.4 and log lines stay the fixed strings of `C/page/call-session.ts:84–89`.

**In storage**, nothing, as today. No reconnect state, retry counter or "was in a call" flag is written to `localStorage`, `sessionStorage`, IndexedDB or the Cache API. The acceptance check "all four are empty after a join" (`amendment-2026-12-06-h264-c3.md:320`) is extended to "and after three reconnects".

**A reload is not made automatic.** A reloaded page has an empty memory. To rejoin by itself it would have to read the room key and the token from browser storage. I read the accepted reasoning before proposing to keep it:

- The spec: "Guest handles SHALL remain in page memory only… reload SHALL lose the current credential/owner copy, join nothing and expose `invite_needed`" (S:108), with a scenario that tests it (S:55–59). The design says "no application persistent storage or IndexedDB key caching is allowed" (`design.md:64`) [read].
- The reason behind it still holds. Storage outlives the tab. Anyone who later uses that browser profile could rejoin while the token lives, and could decrypt any recording of that call for ever, since the key does not expire. A link guest's key is already in browser history (`design.md:66`), so for them the gain from the rule is small. For the owner and for anyone who joined by paste the key has never been written anywhere, and for the owner the stored value would have to be the raw key, because the owner's page needs the bytes to compose invites (`C/call/credential.ts:113–115`).
- A reloaded reader also loses its replay protection marks by design (S:22, "Reload SHALL discard the mark"; `design.md:47`), and a reloaded publisher must mint a new generation (S:151). So a reload is a new participant instance in every respect. Hiding that behind an automatic rejoin would make it look like a reconnect when it is not one.

So the rule is: **the page reconnects by itself for as long as it stays loaded; a reload or a closed tab needs the invite again.** Two small things make that less sharp, neither of which stores anything:

- While in a call the page registers the browser's standard "leave this page?" prompt, so an accidental reload or tab close asks first.
- The text after a reload says what to do: "No call key. Open your invite link again, or paste it here." A link guest's invite is normally still in their history or their messages.

### 3.9 The admission provider

Today the core takes `token(): string` (`C/call/session.ts:187–188`). That becomes one small interface, and the call library knows nothing else about where admission comes from:

```ts
interface AdmissionProvider {
  /** The token for the next dial, or why there is none. Never throws. */
  current(nowSec: number): { ok: true; token: string } | { ok: false; why: "expired" | "ended" };
  /** The relay closed a session with `expired` for this token. */
  rejectedAsExpired(token: string): void;
  /** Called when a new token may be available. Returns a disposer. */
  onChange(fn: () => void): () => void;
  /** Optional. Try to obtain a fresh token without the person. Absent today. */
  renew?(): Promise<boolean>;
}
```

- **Today's provider** wraps `Admission` (`C/call/admission.ts`). `onChange` fires when the refresh box applies a paste. There is no `renew`: the page has no API credential (`C/call/owner-token.ts:3–6`).
- **A later IdentiKey provider** implements `renew` with a login the page holds, for the owner or for a guest who has an identity, and the loop calls it before entering `admission_expired`. Who may be admitted, and whether a guest's time can be extended, are that provider's rules. The loop does not change.

### 3.10 The hook for a later key change

Part 3 needs the page's key state to be independent of the connection (round 3 §5.8, last row). The hook is the list of steps the loop runs after installing a connection (§3.3). Today it has two entries: reconcile the readers, and ensure the publisher. A key change adds entries to that list, such as announcing the streams of every generation the page is sealing under and re-establishing whatever watch delivers new keys. Each step gets the new connection and must be safe to run again on the next reconnect. Nothing else in this proposal needs to change for part 3.

## 4. States and text

Wording is a proposal for `mjolnir-rurh.5`, which owns the page's text.

| State | New? | Text | Leaves when |
|---|---|---|---|
| `connecting` | no | "Connecting…" | Connected. Now retried without limit |
| `reconnecting` | meaning widened | "Connection lost. Reconnecting…" | Connected, by itself |
| `relay_refusing` | yes | "The relay is not admitting this device. If the host removed you, ask them for a new invite. Still trying…" | Connected by itself, or the token expires |
| `admission_expired` (owner) | yes | "Your admission has run out. Run the command below and paste its output to continue. The call is kept for 30 minutes." | A valid paste, by itself after that |
| `admission_expired` (guest) | yes | "This device's admission has run out. Ask the host for a fresh invite and paste it below." | A valid paste |
| `call_ended` (guest) | text only | "This invite has run out. Ask the host for a new invite link to come back." | A new invite |
| `page_outdated` | yes | "This page is out of date. Reload it, then open your invite again." | Reload |
| `left` | text only | "You left the call. To come back, open your invite again." | — |
| `reconnect_failed` | removed | — | The loop never rests in it |
| `reconnect_kept` | no | unchanged | — |

## 5. Failure cases

| What happens | Result |
|---|---|
| The relay restarts | Every page sees `restarting` or `lost`, retries with jitter and returns. Same generations, same keys |
| Wi-Fi drops for a minute | `lost`. Readers withdraw and spend nothing. On return, reconcile and continue |
| Laptop sleeps for ten minutes, token still valid | On wake the timers and the `online` hint fire; the loop dials. If the token expired meanwhile, §3.5 |
| The network returns but the relay name does not resolve yet | Dial fails, `lost`, next delay |
| A dial never answers | Abandoned at `DIAL_TIMEOUT_MS`; a late answer is closed |
| The connection comes up and dies within a second, repeatedly | The delay keeps doubling to 15 s because no connection reached `STABLE_MS` |
| First join, relay unreachable | `connecting`, retried. No dead button (G2) |
| First join connects but the publisher cannot start | State `publish_failed`, watching works, and ensure-publisher runs again on the next connection or on "try now" |
| The participant is removed at the relay (part 2) | Close with `refused`. `relay_refusing`, one dial every 30 s until the token expires. If the owner undoes the removal the page returns by itself |
| The owner's token expires mid-call | `admission_expired`, key kept, resumes on paste (decision 1) |
| A guest's call end time passes | `call_ended`, keys discarded, as today |
| Leave during a wait or a dial | The loop stops; a late dial is closed (`C/call/session.ts:316–319`) |
| A second tab joins with the same invite while the first is reconnecting | The second has the greater epoch and wins; the first reconnects, authenticates it and shows the existing superseded state |
| The tab is hidden | Timers are slowed by the browser, so the reconnect may be late. It runs at once when the tab is shown |
| Two relays are configured and the first is down | Each attempt tries them in order (`C/call/session.ts:307`); each gets its own dial limit |

No row needs a person, except the three that are meant to: a token that ran out, a removal, and an outdated page.

## 6. Test plan

Rules carried from both earlier reviews: a test that claims a defect is gone is first shown red on today's code or on a named mutant; a compile failure does not count as red; every new test file is added to `C/scripts/test-manifest.json` so the executed counts are checked; browser runs record only named counter values, never a console.

**Node tests** (`C/call/session.test.ts`, real core, stub ports, fake timers and fake random):

| Test | Red on |
|---|---|
| After a transport close the loop dials again without any call from outside, and ends `connected` | today's code (G1) |
| A first join whose dials fail keeps retrying and `join()` resolves `true` when a later dial answers | today's code (G2) |
| On loss every reader and the self reader receive a withdraw for each active path before any new dial; a reader stub records no probe during the outage | today's code (G3) |
| After reconnect the publisher's epoch is the one from before, and no second publisher was built | mutant: start a publisher on every connection |
| The page's own announcement on the new connection does not supersede it | mutant: feed the self reader equal epochs |
| Delays double from 500 ms to 15 s, each within half to whole of its step; a connection of 30 s resets them; one of 1 s does not | mutant: reset on every success |
| A dial that answers after its limit is closed and never installed | mutant: no limit |
| `expired` stops dialing; a provider change starts it at once; `refused` dials every 30 s; `incompatible` stops for good | one mutant per cause mapped to `lost` |
| Leave during a wait, during a dial, and during the resume steps: nothing dials or installs afterwards | mutant: loop not bound to the session root |
| Camera and microphone come back as last chosen after ensure-publisher; screen sharing does not | mutant: always both on |
| No cause, state or log line contains a URL, a token or a close reason string | mutant: pass the error text through |

`C/page/ports.test.ts` and a new adapter test cover the mapping from the pin's close values to the six causes, using the pin's own error types.

**Real-browser checks** (the existing harness under `C/browser/`, against a relay built from this repository in a disposable VM, never production; Chromium and Firefox; the candidate page artifact):

1. **Relay restart.** Two participants in a call with frame counters rising (`data-frames`, `C/page/app.ts:256`). Restart the relay process. Both pages return to `connected` with no input, and each page's counter for the other rises again. Neither page shows `superseded_by_another_instance`. Recorded, not promised: seconds from restart to frames.
2. **Path loss on one side.** Drop that page's UDP to the relay for 20 s at the VM firewall, then restore. That page shows `reconnecting` and returns. The other page shows the waiting state for that person, then playing, and its tile is the same element as before.
3. **Probe budget.** In run 2, the returning page's reader for the other person plays again within a bound fixed before the run. This is the browser-level check of G3.
4. **Token expiry, guest.** Mint with a short `ttl` (`lib/mjolnir/relay/mint.ex:93–99`). Hold the path down past expiry. The page shows `call_ended` with the new text and dials nothing further, checked by a relay-side connection count.
5. **Token expiry, owner.** Same, on the owner. The page shows `admission_expired`. Paste a new mint. The page returns with no other input, and a guest invite composed afterwards still works, which shows the key survived.
6. **Hidden tab.** Run 1 with one page in a background tab. It returns when shown, at the latest.
7. **Second tab during reconnect.** While page A is held offline, open the same invite in page B. Restore A. B publishes, A shows the superseded state.
8. **Storage.** After runs 1 and 2, `localStorage`, `sessionStorage`, IndexedDB and Cache Storage are empty.
9. **Reload.** Reload a page in a call: the prompt appears; after confirming, the page shows the no-key state and has joined nothing.
10. **By hand, once per engine, on real hardware:** close a laptop lid for two minutes mid-call and open it. Recorded as observed.

## 7. Implementation, in commits

Each is reviewable alone and leaves the tests green. None changes the reader policy, the bridges or the pinned library.

| # | Commit | Files |
|---|---|---|
| A1 | Backoff schedule and the cause type, pure, with tests | new `C/call/retry.ts`, `C/call/retry.test.ts`, `C/scripts/test-manifest.json` |
| A2 | Typed close cause: `Transport.closed` resolves to a cause; the adapter maps the pin's close values; nothing acts on it yet | `C/call/session.ts`, `C/page/call-session.ts`, tests |
| A3 | Withdraw on loss (G3) | `C/call/session.ts`, `C/call/session.test.ts` |
| A4 | `AdmissionProvider` in place of `token()`; today's provider over `Admission` | `C/call/session.ts`, `C/call/admission.ts`, `C/page/call-session.ts`, `C/page/app.ts`, tests |
| A5 | The loop: first join, loss, dial limit, schedule, causes, `wake` port. Removes `reconnect_failed` as a resting state (G1, G2, G5) | `C/call/session.ts`, `C/call/session.test.ts`, `C/page/call-session.ts` |
| A6 | Ensure-publisher and the remembered camera and microphone choice | `C/call/session.ts`, tests |
| A7 | Page: new states and text, "try now", the `online` and visibility hints, the leave-page prompt | `C/page/app.ts`, `C/page/copy.ts`, `C/page/boot.ts` (text only) |
| A8 | Owner keeps the call through token expiry, bounded (decision 1). Separate so it can be left out | `C/call/admission.ts`, `C/page/app.ts`, tests |
| A9 | Browser checks 1–9 and their run list | `C/browser/`, `C/scripts/test-manifest.json` |

A page change ships as a new call page artifact, and a controller deploy on production must carry it (`docs/runbooks/call-page-rollout.md`). No relay change and no controller change are needed for this part.

## 8. What I could not establish from the code

- **How long a page takes to notice a silent path loss.** It depends on the QUIC idle timeout and keep-alive that the browser and the pinned client negotiate. I did not read them. Browser check 2 measures it.
- **What a refused dial looks like to page script.** §3.4 assumes it is indistinguishable from a network failure and is designed not to care. Q3 assumption A18 is still open for this reason.
- **Whether the pinned `Connection.connect` can be cancelled from outside.** I read only that its WebTransport dial races a cancel promise (`JS/net/src/connection/connect.ts`, the `dialWebTransport` function). The design abandons and later closes a slow dial instead of cancelling it.
- **That an accepted read session ends promptly when the transport dies**, and that encoders go idle with no subscriber during an outage. Both are inferred from `C/bridge.ts:1252–1259` and the `active` signal described at `C/page/ports.ts:44–45`. Neither is needed for correctness; both affect how quiet the page is while offline.
- **How the relay treats two sessions announcing the same path** during the manual make-before-break reconnect. The round-3 review cites `openspec/specs/relay-room-auth/spec.md:249` for two live admissions sharing a path. I did not read the relay code for it. The automatic path has no overlap, because the old connection is already gone.
- **Whether the relay's `Expired` close reaches the page as code 0x18 in both browsers.** I read the mapping on both sides and ran nothing. Browser checks 4 and 5 show it.

## 9. Decisions for the owner

1. **When the host's own admission runs out in the middle of a call, should the host's page end the call, or pause and wait for a fresh one?** Today it ends the call at that second and the call's key is destroyed, so every invite the host sent stops being extendable and the host cannot come back as host. *Recommended: pause.* The page keeps everything for 30 minutes and continues as soon as the host pastes a fresh admission. The other participants stay connected to each other the whole time.

2. **Should a reload bring a person back into the call by itself?** It can only do so if the page stores the call's key in the browser, where it stays after the tab is closed and can be used by anyone who later uses that browser. *Recommended: no.* The page reconnects by itself for as long as it stays open, asks before an accidental reload, and after a reload tells the person to open their invite again.

3. **When a guest's invite time runs out and the host gives them a fresh invite, may the guest paste it into the open page and simply carry on?** Today the answer is no: a guest's call ends at the time on their first invite whatever they paste later, so they must leave and rejoin with the new link (your answer 6 of 2026-11-24). Only the host can issue the fresh invite either way. *Recommended: yes*, as a small follow-up after this work, because it is the difference between a pause and a dropped call for that guest. If you prefer to keep the current rule, nothing in this proposal changes.
