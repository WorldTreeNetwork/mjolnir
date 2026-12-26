# C4 key replacement, round 3: no dead ends, two modes, relay revocation

**Status: PROPOSED.** Design only. This round changed no product code, no test, no tracker entry and no other repository. It ran nothing: no test, no build, no browser, no relay.

Round 1 is [`proposal-2026-12-26-c4-rekey.md`](proposal-2026-12-26-c4-rekey.md), sent back by [`reviews/2026-12-26-c4-rekey-architecture-advise.md`](reviews/2026-12-26-c4-rekey-architecture-advise.md). Round 2 is [`proposal-2026-12-26-c4-rekey-r2.md`](proposal-2026-12-26-c4-rekey-r2.md), sent back by [`reviews/2026-12-26-c4-rekey-r2-architecture-advise.md`](reviews/2026-12-26-c4-rekey-r2-architecture-advise.md). Both stay as history. Where they differ from this document, this document is current. A reader does not need them: every term used here is defined here.

This round designs to four decisions the owner gave on 2026-12-26:

1. A failed or slow key replacement must never shut a room down or leave a valid participant unable to get back in easily.
2. An old key staying in use for a bounded time is an accepted risk, of the same kind as a removed member's access token staying valid until it expires. A revocation list at the place where access is granted is the proposed mitigation.
3. If strongest security and never losing each other cannot both hold, the room chooses between two modes. Even the strict mode must not strand people.
4. The call code stays independent of where membership and removal facts come from. Today's relay-token mint is the first source. IdentiKey is a later one.

## How to read the evidence

Every factual claim about code carries one of three marks.

- **[read]** I read the source named beside it during this round.
- **[inferred]** I concluded it from something I read, and did not read or run the thing itself.
- **[run]** would mean I executed it. Nothing in this document is marked [run], because I ran nothing.

Paths: `cc/` is `clients/call-crypto/`. `pin/` is the JavaScript tree of the pinned moq revision `4a6f522483168ace392718d68b58a402533c897d`, read from the local copy `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/js`. `rs/` is the Rust tree of the same checkout. `relay/` is `native/mjolnir_relay/`. Another change is editing the subscription code in `cc/` at this time, so this document names files and functions there and gives no line numbers. Line numbers are given only for the pin, the relay and the controller.

What I read is listed in section 13, with what I did not read.

## Words used here

- **Room.** One call. The relay knows it as the root `t/<owner id>/<room>`.
- **Label.** A participant's name in the room, such as `alice`. It is the first path segment of everything that participant publishes.
- **Relay token.** A signed token that lets one label connect to the relay for one room. It is not a content key.
- **Room key.** The 32-byte secret from which all media keys of the room are derived.
- **Generation.** One room key, numbered 1, 2, 3 and so on. The number is the value the pinned library calls `kid`.
- **Key change.** Replacing generation `g` by generation `g+1`. Earlier rounds called this rekey.
- **Envelope.** The message that carries a new room key to the people who may have it. It is signed by the owner and holds one sealed copy of the key per remaining participant.
- **Stream.** One participant's protected broadcast under one generation. A participant in the middle of a key change may have two streams, one per generation.
- **Fence.** The point after which a page admits no new encryption under a given key.
- **Owner.** The participant whose page created the room key and can issue envelopes.
- **Removed member.** A person the owner removed. They still hold every room key they were given and, until it expires or is revoked, their relay token.

---

## 1. Summary

- **Key delivery moves into the room.** Earlier rounds delivered a new key as a link that each person pastes by hand. A person who missed the link could not recover alone, which is the dead end the owner rejected. In this design the owner's page publishes a signed envelope in the room, every participant's page picks it up and installs the key without anyone acting, and every participant republishes the envelope so that a person who was away can fetch it later from whoever is present. This needs two new fields in the invite: a per-guest key for opening that guest's copy, and the owner's signature-verification key.
- **A key change never touches the relay token**, so a key change and a reconnect can no longer interfere.
- **Two ways to change the key**, chosen per change by the owner, with a room default:
  - **Overlap** (the default mode). Each sender starts a stream under the new key and keeps the old stream for `OVERLAP_MS` (30 s) more. Nobody who is connected loses anyone. The price is that media sent during that time can still be read with the old key by someone who can get the encrypted stream.
  - **Cut** (the strict mode). Each page stops using the old key the moment it has the new one. Media sent after that is unreadable with the old key. The price is that two people cannot hear each other for the short time in which one has the new key and the other does not yet. That ends without anyone acting.
- **No state strands a valid participant.** Every failure keeps the generation in use and retries. Section 6 lists every state and its automatic exit.
- **The revocation list fits the implementation and is small to build.** Section 7 answers the owner's question from the source. In short: tokens already carry a unique id and the label; the relay today can refuse a token only by its expiry; the pinned relay library can end a live session when told to, but production starts every session with a handle that cannot be told; the missing parts are a list, an endpoint, and that wiring.
- **First release: removal by relay revocation only, no key change.** It is the smallest part, it cannot hurt anyone else's call, every later mode needs it, and its guarantee can be stated exactly. Section 10.

---

## 2. Liveness invariants

These hold in both modes. A design change that breaks one of them is a defect.

**L1. A key change never ends a call.** No step of a key change closes a connection, ends a session, or makes the page leave. If any step fails, the page stays on the generation it was using and tries the step again.

**L2. Nothing waits for another person.** No step waits for an acknowledgement from another participant, from the owner, or from the relay. A page acts on what it holds and on its own clock.

**L3. A valid participant who missed a key change recovers alone.** A participant who was disconnected, suspended or slow during any number of key changes gets the current key by holding only what a first join gave them (their invite's keys and a relay token that is still valid), provided at least one participant who has the current key is connected. Nobody has to send them anything.

**L4. Every state has an automatic exit**, with four exceptions that need a person. Each is deliberate and is justified in section 6: the participant was removed; the relay refuses the participant's token; the page was reloaded and holds no invite; the call reached its end time. The last two exist today and are not created by this design.

**L5. Losing the owner stops key changes and nothing else.** If the owner's page closes or reloads, no further envelope can be issued. Everyone stays connected on the current generation. Removal is then possible only at the relay (section 7) or by ending the call.

**L6. How long a connected participant can be silent or unseen because of a key change.**

| Mode | Bound |
|---|---|
| Overlap | Zero by construction, as long as the receiving page accepts the sender's new stream within `OVERLAP_MS` (30 s) of that stream being announced. If it takes longer, the receiver loses that sender until its own page accepts the new stream. That is retried without limit. |
| Cut | For each pair, from the moment the first of the two installs the new key until the second has installed it and accepted the first one's new stream. Expected about a second or two for connected pages. This design does not bound it, because it depends on the relay delivering the envelope. It ends without anyone acting. |

---

## 3. What each attacker can read, and for how long

Times used below, for one key change:

- `T0`: the owner's page publishes the envelope.
- `d(s)`: how long the envelope takes to reach sender `s` and be opened there. Expected about a second for a connected page. Not bounded by this design and not yet measured.
- `a(s)`: how long `s` then takes to announce its new stream. Local work. Retried until it succeeds.
- `Tr`: the relay applies the revocation of the removed member's token. Target: within 2 s of the owner's revoke call. Not yet measured.

**When each sender stops using the old key:**

| Mode | Sender `s` writes nothing more under the old key after |
|---|---|
| Overlap | `T0 + d(s) + a(s) + OVERLAP_MS`. Default `OVERLAP_MS` = 30 000. If the new stream cannot start, the old one continues and `a(s)` grows until it can (section 5.8). |
| Cut | `T0 + d(s) + QUIESCE_MS`. Default `QUIESCE_MS` = 250. Only frames handed to the encryptor before `T0 + d(s)` are covered by that 250 ms. No frame captured later is ever encrypted under the old key. |

**When each receiving page stops showing media that only the old key authenticates:**

| Mode | A page shows old-key media of label `L` until |
|---|---|
| Overlap | `L`'s new stream is authenticated there, plus at most `HANDOVER_MS` (2 000); or `RETAIN_MS` (120 000) after the page installed the new key, whichever comes first. Removed labels: not at all after install. |
| Cut | The page installs the new key. Nothing afterwards. |

Everything sent before `T0` was sent to the removed member as a participant. They may have recorded it. No design recalls that.

| Attacker | Overlap (default) | Cut (strict) |
|---|---|---|
| **Removed member with the old key and a relay token that still works** (the relay revocation was not made, or has not applied yet) | Can fetch and read each sender's media until that sender's old-key stop time above. After that, nothing new. Until the token expires (at most 3 600 s after it was issued) they also see who is present and when, and can publish under their own label only. Pages that installed the new key ignore that label at once. | The same, with the cut stop time. In practice the readable window is the delivery time `d(s)`. |
| **Removed member whose token is revoked or expired** | From `Tr` on, receives nothing from our relay: no media, no presence. Between `T0` and `Tr` the row above applies. This rests on our relay doing its job. It is not a cryptographic guarantee. | The same. |
| **Removed member who gets the encrypted stream some other way** (from whoever operates the relay, from a participant who forwards it, from a compromised host) | Revocation does not help. They read each sender's media until that sender's old-key stop time. | The same, with the cut stop time. |
| **Relay operator working with a removed member** | Everything in the row above. In addition the relay can show a page forged old-key media under another participant's label until that page stops accepting the old key for that label (first table above: usually a few seconds, at most 120 s). The relay can also keep the envelope from reaching one sender, who then never switches. That sender's media stays readable until the sender's session ends, which for a guest is the end of their token's life, at most 3 600 s. | No forgery window: a page that installed the new key accepts nothing under the old one. Withholding the envelope works the same way and has the same bound. Section 5.10 says why this design does not close it. |
| **Relay operator alone, holding no key** | Reads no content, ever. Always sees who is connected, when, how much they send, when the key changes and which labels were removed. Can delay or drop anything. | The same. |
| **Outsider with no token and no key** | Nothing. Cannot connect to the relay for the room and holds no key. | The same. |

Two limits apply to every row. A guest's invite holds that guest's key for opening envelopes; if a remaining guest's invite reaches the removed member, the removed member can open the new key as that guest, exactly as a leaked invite lets anyone join today. And the page's script is served by the operator, which is the trust boundary the owner accepted on 2026-11-23 (`tasks.md`, recorded decision); an operator who serves a changed script defeats both modes.

---

## 4. What the code says today

The design rests on these facts.

**Relay tokens.**

- F1. One place issues relay tokens: `Mjolnir.Relay.Mint.issue/5`, reached only from `POST /api/relay/rooms/:room/participants/:participant/token` [read: `lib/mjolnir/relay/mint.ex`, `lib/mjolnir/api/router.ex:261-297`; a search of `lib/` found no other caller].
- F2. The caller must be a user with the `relay:join` scope. The room's owner id comes from the caller's identity. A guest cannot mint [read: `mint.ex:79-85, 143-148`].
- F3. The signed claims are exactly `root` (`t/<owner>/<room>`), `publish` (`["<participant>/**"]`), `subscribe` (`["**"]`), `iat`, `exp` and `jti`, a fresh 16-byte random id [read: `mint.ex:260-281`]. There is no `sub` claim. **A participant is identified in a token by the root together with the publish pattern.** The `jti` identifies one token, and one participant can hold several.
- F4. Lifetime defaults to 3 600 s and is capped by `MJOLNIR_RELAY_TOKEN_MAX_TTL`, which itself defaults to 3 600 [read: `mint.ex:7, 120-124, 201-212`]. The relay refuses a token whose `exp - iat` exceeds its own maximum [read: `relay/src/lib.rs:113-123`].
- F5. The controller logs the `jti` and keeps no record of issued tokens [read: `mint.ex:33-35`; a search of `lib/` for `jti` found only that file].

**Relay admission.**

- F6. The relay verifies a token against the public key set, checks the time profile and the root, and builds a grant from root, publish, subscribe and expiry [read: `relay/src/lib.rs:306-330, 146-152`]. The pinned claims type parses `jti` into `Claims.id`, documented as the identifier "which its issuer may record to revoke it" [read: `rs/moq-auth/src/claims.rs:141`]. Our `grant_from` drops it.
- F7. **There is no revocation today.** A token is refused only for signature, profile, root or expiry [read: `relay/src/lib.rs:113-144, 306-330`].
- F8. The key set is a file that the relay re-reads once a second, and it writes back a hash of the set it is using [read: `relay/src/main.rs:382-410`]. That is a working pattern for handing the relay a small list.

**Live sessions.**

- F9. At the pin, each WebTransport session holds a lease on its grant. When the lease ends, the relay aborts the session: `why = lease.ended() => { session.abort(crate::auth::error(&why)); ... }` [read: `rs/moq-relay/src/connection.rs:436-439`]. A lease can be ended from outside with `lease::Producer::revoke(reason)` [read: `rs/moq-auth/src/lease.rs:266-270`].
- F10. Production gives each WebTransport session `moq_auth::lease::Consumer::fixed(grant)` [read: `relay/src/lib.rs:196-197`, called from `relay/src/main.rs:372-380`]. The pin describes that as "a lease on a grant nobody drives: it never changes and is never revoked" [read: `rs/moq-auth/src/lease.rs:338-339`]. So **today the relay can end a live WebTransport session only at the token's expiry.**
- F11. Our crate already contains a second admission function, `spawn_shared_web_guard`, that keeps a `lease::Producer` per session [read: `relay/src/lib.rs:213-272`]. Only a test uses it [read: `relay/tests/mixed_admission.rs:90`]. It shows the wiring a revocation needs.
- F12. Iroh sessions run in our own loop, which already selects on expiry and then calls `session.abort` [read: `relay/src/iroh_sessions.rs:272-303`]. One more branch can end a session on revocation.
- F13. The relay's carry patches change `rs/moq-relay/src/connection.rs` and `auth/refresh.rs` [read: the file list of `relay/carry/*.patch`]. I read F9 in the public pin, not in the patched tree, which is not materialized in this checkout. Whether F9 survives the patches is assumption A1.

**The pinned encryption path.**

- F14. One room key and one label give one opaque path segment: the broadcast path is `<label>/<opaque>/<epoch>`, where `opaque` is derived from the secret, the generation number and a context that contains the label [read: `pin/e2ee/src/credential.ts:56-60`, `cc/call/credential.ts` `contextFor`, `cc/page/ports.ts` reader and publisher factories]. A page that holds two generations can therefore tell which generation an announcement belongs to. A page that holds neither sees only an unknown segment.
- F15. The page acts only on announcements whose path has exactly three segments [read: `cc/call/session.ts`, the announcement feed]. A broadcast on a path with another number of segments is invisible to today's media code.
- F16. A frame is encrypted in this order: check that the group is not aborted; reserve the nonce; `await` the key; call `crypto.subtle.encrypt`; **check again that the group is not aborted**; write the ciphertext to the network group [read: `pin/e2ee/src/group.ts:72-86`, `pin/e2ee/src/key.ts:50-54`]. A write queued behind an aborted group throws at the first check, before a nonce is reserved [read: `group.ts:73, 88-92`].
- F17. A relay token's publish grant covers everything under the participant's own label [read: F3]. One participant can therefore publish two streams at once, and a small extra broadcast, with the token they already hold.

**Custody in the page.**

- F18. The owner's raw key bytes live only in a closure in the owner's page and are lost on reload [read: `cc/call/credential.ts` `startOwnerCall`]. Guests hold a non-extractable handle. The owner composes each guest's invite in the page from a pasted mint response, and the page has no API credential [read: `cc/call/owner-invites.ts`, `cc/call/owner-token.ts`].
- F19. The invite parser refuses any field it does not know [read: `cc/call/invite.ts` `parseInvite`]. New invite fields need a new invite version.

---

## 5. The protocol

### 5.1 What an invite holds

Today an invite holds the relay token, the room key, its generation number, the root and the label. This design adds two fields and raises the invite version to 2 (F19):

- `w`: this guest's **opening key**, 32 bytes, different for every guest. The owner's page derives it from a master secret it keeps beside the room key: `w = HKDF(master, "mjolnir-call/v1/open" || root || label)`. The owner can derive any guest's opening key again at any time, and no guest can derive another's.
- `ok`: the owner's **verification key**, the public half of a signing key pair that the owner's page generates at call start and keeps as a non-extractable key.

The room key stays in the invite, so a first join works exactly as today and needs no envelope.

### 5.2 The envelope

An envelope is one byte string of at most `ENVELOPE_MAX_BYTES` (16 384). It has three parts.

1. **Header**, readable by anyone: the root, the new generation number `g+1`, the transition (`overlap` or `cut`), and the labels removed by this change.
2. **Slots**, one per remaining participant, at most 64. A slot is the new room key sealed with AES-GCM under a key derived from that participant's opening key and the generation number, so each sealing key is used for exactly one message. The header is bound into every slot as associated data.
3. **Signature** by the owner over header and slots.

A page accepts an envelope only if the signature verifies under `ok` from its own invite, the root is its own, and the generation is greater than the newest it holds. Then:

- If a slot opens with its opening key, it **installs** the new generation (5.4).
- If the header lists its own label as removed, it is **removed** (section 6).
- Otherwise it ignores the envelope and stays as it is.

An envelope that does not verify, or whose generation is not greater, is ignored. Replaying an old envelope therefore does nothing, and nobody without the owner's signing key can make a page change generation or believe it was removed.

The call code never looks inside an envelope. Making and opening envelopes belongs to the provider of section 8. The format above is the first provider's.

### 5.3 Publishing and finding envelopes

- The owner's page publishes the envelope as a small unprotected broadcast under its own label, on the four-segment path `<label>/~keys/v1/<generation>`. Four segments keep it out of the media code's way (F15). It needs no protection of its own: the slots are sealed and the whole is signed.
- **Every page that installs a generation republishes the same bytes** under its own label, on the same form of path, and withdraws the envelope of the generation before it. The envelope is therefore available for as long as anyone who has the current key is connected, with or without the owner.
- Every page keeps a standing watch on `~keys` announcements from all labels and fetches any envelope whose path names a generation above its own. The number in the path is only a hint. The signature decides.

What the relay learns from this: that the key changed, when, how many slots there are, and which labels were removed. It already sees every label and every connection.

### 5.4 Installing a generation

Installing is local and cannot fail halfway. It means: keep the new key handle; start reading the new generation's streams of every label that is not removed (5.7); stop showing the removed labels at once and drop what is buffered for them; begin the sender's transition (5.5 or 5.6) if the page publishes; republish the envelope.

Installing changes nothing about the connection or the token.

If the installed generation is more than one above the one the page held, the page was away for more than one change. It then drops everything of the older generations at once, whatever the transition says, because the header lists only the labels removed in the last change and the page cannot know who was removed in between. The cost is a short gap for that one page, which ends when the new streams are accepted.

### 5.5 Overlap: what a sender does

1. Start a stream under the new generation, from the same camera, microphone and encoders. Nothing is captured twice; the same encoded frames are encrypted once per generation.
2. Announce it. From this moment both streams are live.
3. Write the old stream's end time once: `OVERLAP_MS` after the new stream's announcement. The page checks elapsed time before every old-key encryption, and does not rely on a timer alone, because browsers slow timers in hidden tabs.
4. At the end time, fence the old stream: admit no new old-key encryption, abort the groups still open, ask every old track to finish, and withdraw the old stream when those have settled or after `RETIRE_SETTLE_MS` (2 000), whichever comes first. Tracks still open at that point are aborted.
5. Release the old key handle when no reader of this page needs it either.

A page seals under at most two generations. If a further envelope arrives during an overlap, the oldest generation is fenced at once and the overlap clock starts again for the pair that remains.

Cost: each frame is encrypted twice for at most `OVERLAP_MS` per change, and the page uploads both streams only while each has a subscriber, since the relay pulls a track only when someone asks for it [inferred from the pull model of the transport; not measured].

### 5.6 Cut: what a sender does

1. Stop handing new frames to the old stream. This is immediate and synchronous.
2. Start and announce the stream under the new generation. The two steps do not wait for each other.
3. Wait until every old-key write already in flight has settled, for at most `QUIESCE_MS` (250).
4. Fence the old stream as in step 4 of 5.5.

Between step 1 and the announcement in step 2 the participant sends nothing that anyone can use. That gap is the time the page needs to start a stream. If starting fails it is retried with a delay that doubles up to `START_RETRY_MAX_MS` (10 000), for as long as the session lasts. There is no final failure state and nothing for the person to press.

`STRICT_PREPARE_MS` (default 0) lets the page prepare the new stream before step 1 for at most that long, which removes the gap and extends old-key use by the same amount. It is a named choice for the owner (decision D8), not a default.

### 5.7 What a receiver does with two generations

For each label, a page presents one stream at a time.

**Overlap.**

- A label whose old stream the page had already accepted keeps that stream. The page looks for no other stream of that label under the old key.
- The page starts looking for the label's stream under the new generation at once, including streams that were announced before it installed the key.
- When the label's new stream is first authenticated, the old key loses its authority for that label on this page. The picture and sound change over when the new stream delivers its first media, or `HANDOVER_MS` (2 000) after authentication, whichever is first. The old reader is then closed and its buffers dropped.
- If no new stream has been authenticated `RETAIN_MS` (120 000) after the page installed the key, the old reader is closed and the label shows that it is waiting for that participant's key. The end time is written once and later changes never move it. It is checked before any old-key media is delivered, not only by a timer.
- Both readers of one label share one probe allowance, as round 2 specified and its review accepted (the per-label gate: one probe at a time, twelve starts per rolling minute).

**Cut.** On install the page closes every reader under the old key and drops their buffers. Each label shows a waiting state until its new stream is accepted.

In both modes a participant who has not installed yet keeps reading the old streams for as long as their senders keep them.

### 5.8 Missing a change, and every failure

| What goes wrong | What happens | How it ends |
|---|---|---|
| A participant is disconnected or suspended during one or more changes | On return its standing watch finds the newest envelope, republished by whoever is present. It installs that generation directly. | By itself, as soon as it is connected and one up-to-date participant is present (L3). |
| A participant is connected but the envelope has not reached it | It stays on the old generation and keeps sending and reading under it. Overlap: others still hear it for up to `RETAIN_MS` after they installed. Cut: others do not hear it. | When the envelope arrives. The watch is re-established with a capped delay if it fails. |
| An envelope fails verification, or no slot opens | Ignored. The page stays as it is. | No exit needed. |
| The owner's page cannot make or publish the envelope | Nothing was published, so nothing changed for anyone. The owner's page reports the failure. | The owner's page retries with a capped delay until it succeeds or the owner cancels. |
| The owner disappears right after publishing | Whoever fetched the envelope republishes it, and the change completes without the owner. If nobody fetched it, the room stays on the old generation and nobody is cut off. | By itself. |
| A sender's new stream cannot start | Overlap: the old stream continues past `OVERLAP_MS`, because the clock starts at the announcement. The sender's page and the owner's page both show that this participant is still on the old key. Cut: the sender is silent. In both, the start is retried without limit. | When the start succeeds. In overlap the owner can also issue a cut. |
| An old track cannot finish because an encryption never returns | After `RETIRE_SETTLE_MS` it is aborted and the old stream is withdrawn. | By itself. This departs from the accepted wording "finish old tracks" for the stalled case only (decision D7). |
| A receiver cannot accept a sender's new stream | Overlap: it keeps the old one until handover or `RETAIN_MS`, then waits. Cut: it waits. Probing continues under the existing limits. | When a new stream is accepted. |
| Two envelopes arrive close together | Only the greater generation matters. The older attempt's stream is retired when it arrives, and is never installed over the newer one. | By itself. |
| The connection drops in the middle of a change | The key state belongs to the page, not the connection. After reconnecting, the page announces the streams of the generations it is sealing under and resumes its clocks from where they were. | By the existing reconnect. |

No row ends the session, and no row needs a person other than the owner retrying their own action.

### 5.9 The round-2 P0, answered for each mode

**The finding.** A write can pass the abort check and reserve its nonce before the fence, and then call `crypto.subtle.encrypt` after it, because the pinned code awaits the key in between [read: F16, `pin/e2ee/src/key.ts:50-54`]. Round 2 claimed that no old-key WebCrypto call *begins* after the fence. That claim is false at the pin.

**What actually leaves the page.** After the WebCrypto call returns, the pinned writer checks again whether its group was aborted and throws if it was, before writing to the network group [read: `pin/e2ee/src/group.ts:78-80`]. The fence aborts every open group. So the output of a late call is dropped inside the page. The pinned code serializes writes per track [read: `group.ts:63-70`], so there is at most one such call per old track, and its plaintext is a frame that was handed over before the fence.

**Overlap mode.** Until the old stream's end time the old key is in legitimate use, so there is nothing to fence at install. At the end time the fence applies and the paragraph above holds: a call that begins after the end time encrypts a frame captured before it, and its output is never written. The bound of section 3 is therefore exact when stated as *no old-key ciphertext is written to any track after the end time*. A late call begun is harmless within that bound, and the acceptance test counts both: ciphertext written after the end time must be zero, and calls begun after it are recorded with a ceiling of one per old track.

**Cut mode.** Three ways to close the gap were considered.

| Option | What it is | Cost |
|---|---|---|
| **A. Wait, then fence** (proposed) | The bridge stops handing frames to the old stream, waits for every outstanding old-key write to settle, and only then fences. With nothing outstanding, no call can begin afterwards. This is `QUIESCE_MS` in 5.6. | No change to the pin. Up to 250 ms between having the key and fencing, covering only frames already handed over. Normally a few milliseconds [inferred]. The bridge must register every write and every track it is still creating, which round 2's review also required. |
| **B. Patch the pinned library** | Add a cancellation check after the key is ready and before WebCrypto. | We carry a patch on a pinned dependency whose 1 379 files are verified by hash. Every pinned result (C1, C2, C5, vectors, the page artifact) is produced again on the patched tree, and the patch is carried or upstreamed at every pin move. |
| **C. Upgrade the pin** | Move to a revision that has such a check. | Whether one exists is unknown to me. It reopens every pinned gate. |

Option A leaves one abnormal case: a write that has not settled after `QUIESCE_MS`, which means WebCrypto or key derivation is hung. The page fences anyway. A call may then begin late, its output is dropped as above, and the page reports it. Option B would close that case too. I recommend A, and stating the strict claim as: *no old-key ciphertext is written after the fence; no old-key encryption begins after the fence unless a write was still outstanding after `QUIESCE_MS`, which is reported.* That wording needs the owner's approval because it replaces an accepted sentence (decision D6).

### 5.10 Considered and not proposed

- **Keeping pasted replacement links as the only delivery.** A participant who did not receive the link cannot recover without the owner sending something. That contradicts L3. The paste box stays for refreshing a relay token, which is what it does today.
- **A lease on the key renewed by the owner** (pages stop sending unless the owner confirmed the generation in the last few seconds). It would bound old-key use even when the relay withholds the envelope. It would also silence the whole room whenever the owner's page closes, and an owner who reloads cannot come back as owner (F18). That is a room that stops, which the owner ruled out.
- **Stopping a sender on signs that others moved on** (strict mode, before it has the envelope). The signs are unauthenticated announcements. Any current participant could silence the others by faking them.
- **A positive member list in the envelope**, so that pages show only listed labels. A missed update would hide a valid participant. Anyone who authenticates under the current key is a member, and that fails open for liveness.

---

## 6. States of a participant's page

"Auto" means the page leaves the state without any person acting.

| State | Sending | Receiving | Entered when | Left when | Auto? |
|---|---|---|---|---|---|
| **Current** | Under the newest generation it holds | That generation | Joined, or a transition finished | A newer envelope is installed | n/a |
| **Overlap** | Under both generations | New streams where accepted, otherwise the old ones | Installed an `overlap` envelope | Old stream's end time; or a newer envelope | Yes |
| **Overlap, new stream not started** | Old generation only | As above | The new stream's start failed | A retry succeeds; or a `cut` envelope arrives | Yes |
| **Cutting over** | Nothing usable until the new stream is announced | New generation only | Installed a `cut` envelope | The new stream is announced; retried without limit | Yes |
| **Behind** | Old generation | Old streams while their senders keep them | Others use a generation this page does not hold | The envelope arrives and is installed | Yes, when one up-to-date participant is connected |
| **Peer waiting** (per label) | n/a | Nothing from that label | That label's new stream is not accepted yet, or the label is still on an older key that this page no longer reads | The label's stream under this page's generation is accepted | Yes |
| **Reconnecting** | Nothing | Nothing | The connection dropped | The existing reconnect succeeds; the key state is kept | Yes, until the call's end time |
| **Removed** | Nothing | Nothing | A verified envelope lists this page's label as removed | A later verified envelope has a slot for this label again; the page keeps watching while the relay admits it | **Needs the owner.** This is the purpose of removal. The owner can reverse it with one new envelope and no new invite. |
| **Relay refuses this device** | Nothing | Nothing | The relay ended the session or refused the token as unauthorized | The relay admits it again (the page retries with a capped delay); or the call's end time | **Needs the owner** if the label was revoked. A participant revoked by mistake comes back by itself once the owner withdraws the revocation, while their token is still valid. |
| **Invite needed** | Nothing | Nothing | The page was reloaded | The person opens their invite again | **Needs the person.** Existing accepted rule: keys live in page memory only. With the invite, L3 brings the page to the current generation. |
| **Call ended** | Nothing | Nothing | The token's end time passed | A new invite | **Needs the owner.** Existing accepted decision of 2026-11-24. |

The owner's page has one more condition, which is not a participant state: **after a reload it can no longer change the key** (F18). The call continues. The owner can still remove someone at the relay, or end the call.

States from earlier rounds that are gone: `close_old_tab` (there is no replacement link to rejoin with), `removal_pending`, `removal_completion_unknown` and `publish_failed` as an end state (nothing waits on completion, and starts are retried without limit).

---

## 7. The revocation list

### 7.1 Does it fit our implementation?

**Yes.** It fits the token format as it is, needs no change to the pinned relay library as far as I read it, and follows a file-reload pattern the relay already uses. It is new work in three places, none of them large.

What exists (section 4): a token names its room and its label and has a unique id (F3). The relay parses that id and discards it (F6). The relay re-reads a small file every second (F8). The pinned library ends a live session when its lease ends (F9).

What is missing: any list (F7); a way for the controller to tell the relay; a per-session handle that can be told, because production uses the fixed lease (F10); and a record of what to revoke, since issued tokens are not recorded (F5).

### 7.2 What identifies an entry

An entry is **(root, participant label)**, not a token id. Reasons: one participant may hold several tokens, the controller keeps no record of token ids (F5), and a guest cannot mint a token for themselves (F2), so every token for that label was issued by the owner before the removal. The relay matches an entry against a token's `root` and its publish pattern `<label>/**` (F3).

A person who was given two labels, for two devices, needs two entries.

### 7.3 Where it lives, how big, how entries expire

- **Authority: the controller.** A new endpoint `POST /api/relay/rooms/:room/participants/:participant/revoke`, with the same caller rule as the mint: a user with `relay:join` whose identity owns the root. `DELETE` on the same path withdraws an entry made by mistake. The controller stores the list on disk next to its other relay state.
- **While an entry is live the mint refuses that label** in that room. Without this the owner could re-admit a removed label by accident.
- **Lifetime of an entry:** the relay's maximum token lifetime plus 65 s, so 3 665 s by default. Any token issued before the removal has expired by then (F4), and the relay itself refuses a token with a longer life. The 65 s covers the 5 s of issue-time tolerance the relay allows [read: `relay/src/lib.rs:131-133`] and a margin.
- **Size bound:** at most 64 live entries per room, matching the member cap the relay's roster already uses [read: `relay/src/roster.rs:28`], and 4 096 in all. An entry is about 150 bytes. When a bound is reached the revoke call is refused with a clear error, and the owner's remaining option is to end the call. With one-hour expiry I do not expect either bound to be reached.
- **Expired entries are dropped** on every write and on a timer.

### 7.4 How it reaches the relay

The controller writes the whole list to one file, for example `/etc/mjolnir-relay/relay-revocations.json`, by write, sync and rename. The relay re-reads it every `REVOCATION_POLL_MS` (1 000), as it does the key set (F8), and writes back the hash of the list it applied. The revoke call waits up to `REVOKE_ACK_MS` (3 000) for that hash and answers `applied: true` or `applied: false`. So the caller knows whether the relay is enforcing the removal, and no page has to assume it.

If the relay cannot read or parse the file it keeps the last list it applied and raises an alarm. At start with no file it uses an empty list. Whether a relay that starts with an unreadable file should instead refuse all sessions is decision D4. I recommend not refusing: that would close every room on the relay because of an operator fault, and the cut mode does not depend on the list.

### 7.5 What happens to a session that is already open

Today nothing can end it before expiry (F10). The work is:

- **WebTransport:** admit each session with a lease whose producer the relay keeps, as `spawn_shared_web_guard` already does (F11), and index the producers by (root, label). When an entry appears, revoke the matching leases. The pinned code then aborts those sessions (F9, subject to A1).
- **Iroh:** add a revocation branch to the session loop next to the expiry branch (F12).
- **New sessions:** the admission check refuses a token that matches a live entry.

The removed member's connection closes, their broadcasts are withdrawn, and the other participants see that label end. Nobody else's session is touched.

### 7.6 What it gives, exactly

It removes the removed member's access to **encrypted traffic and presence information through our relay**, from the moment the relay applies the entry until their tokens have expired anyway. That guarantee rests on the relay behaving correctly. It is not cryptographic.

It does nothing about ciphertext they already received, about ciphertext they obtain another way, or about the keys they hold. Only a key change addresses those.

### 7.7 How it relates to a key change

The two are independent, and each works without the other.

- A revocation with no key change (the first release) stops delivery through our relay. The room key is unchanged.
- A key change with no revocation stops readability after the old-key stop times of section 3. The removed member can still connect and see who is present until their token expires.
- Together, the readable window through our relay is the shorter of the two.

The owner asked whether an entry can be cleared when a key renewal makes it unnecessary. Its use **for content** does end when every sender has stopped the old key. I recommend keeping the entry until it expires anyway (decision D5): it still denies the removed member the presence information and the ability to publish under their label, it expires within the hour, and it costs a few bytes. Clearing early would give that access back and save nothing.

### 7.8 What has to be built

| Part | Work |
|---|---|
| Controller | The revoke and withdraw endpoints, the stored list with expiry and bounds, the atomic file write, the wait for the relay's hash, the mint's refusal of a revoked label, a list endpoint for the owner |
| Relay | The list loader with reload and hash file, the admission refusal on both transports, the per-session handles and their index, ending matching sessions, an allow-listed log line per refusal and per ended session |
| CLI | `mj relay revoke <room> <label>`, `mj relay unrevoke`, `mj relay revocations <room>` |
| Page | One state and its text for "the relay refuses this device", with a capped retry that never tears the page down |

---

## 8. The provider interface

The call code needs three things it must not decide itself: who may have the key, who was removed, and how a key is sealed to a person. All three enter through one interface. The call code treats an envelope as opaque bytes.

```ts
/** What opening an envelope can tell a page. */
type Opened =
  | { kind: "key"; generation: number; transition: "overlap" | "cut";
      removed: readonly string[]; secret: CryptoKey }   // a slot for this page opened
  | { kind: "removed"; generation: number }             // authentic, and it removes this page's label
  | { kind: "ignore" };                                 // not authentic, not newer, or not for this page

interface KeyProvider {
  /** Every page. Verify and open envelope bytes found in the room. Never throws. */
  open(envelope: Uint8Array, held: number): Promise<Opened>;

  /** Owner's page only. Seal a fresh key for these members. Bytes of at most ENVELOPE_MAX_BYTES. */
  seal(change: { generation: number; transition: "overlap" | "cut";
                 members: readonly string[]; removed: readonly string[];
                 secret: Uint8Array }): Promise<Uint8Array>;

  /** Owner's page only. Membership and removal facts, current ones first, then changes. */
  facts(listener: (fact: MemberFact) => void): () => void;
}

type MemberFact =
  | { kind: "member"; label: string }
  | { kind: "removed"; label: string; enforced: boolean; until?: number };
```

That is three functions and two small types. `open` returns the secret as a non-extractable handle. `enforced` says whether the place that grants access has confirmed it refuses that label, and `until` says when that refusal lapses. The call code uses them only for what it shows the owner.

A second seam is on the server and is not part of the call code: the place that grants access must be able to refuse a member. Section 7 is that seam for today's relay.

**First provider: the invite and the relay mint.**

- `open` and `seal` implement section 5.2 with the opening key and verification key from the invite and the owner's master and signing key in page memory.
- `facts`: a `member` fact when the owner's page composes an invite (it already tracks issued labels, F18). A `removed` fact when the owner removes someone in the page, or pastes the output of `mj relay revoke <room> <label> --json`, which carries `applied` and `until`. The page has no API credential (F18), so the revoke call itself is made from the CLI, in the same way as the mint.

**Later provider: IdentiKey.** Section 8.1 says what exists. The mapping would be: `facts` from a group's roster entries; `seal` and `open` as wraps of the room key to each member's public key; "who may remove" from the group's policy instead of from holding the owner's page; `enforced` from the relay checking a grant against a fresh group head. None of that changes the call code.

### 8.1 What IdentiKey has

I searched six repositories for revocation, removal and key rotation, and read the passages named.

| Where | What it is | Does it fit? |
|---|---|---|
| `identikey-protocol/docs/standards/identikey-keyspace-v1.md` §8 [read] | "Hybrid eviction": an instant step, in which the roster denies and "guardians stop serving bytes", and a cryptographic step, in which the shared key is rotated with a wrap list for the remaining members (`keyspace.epoch-begin`, `keyspace.epoch-commit`). Keys are wrapped to each member's X25519 key. | **It is the same two-layer model as this proposal**: relay revocation is the instant step, the envelope is the wrap list. It is a draft with no crate in that workspace ("Does not implement" in its header), so there is nothing to call today. It is the natural shape for a later envelope provider. |
| `identikey-protocol/docs/standards/identikey-group-v1.md` and `crates/identikey-group` [read: §1, §10, §16, §18] | A group as a governed identity: a signed, witnessed log of roster changes, policy, and grants that can be delegated and revoked (`group.revoke`). A relying party sees a revocation within `head_age` plus 60 s. | Fits as a later source of **membership and removal facts** and of the rule for who may remove (for example two of three owners). It states that it "does not wrap, release, or rotate a secret" and lists shared keys and key epochs as out of scope. It cannot deliver the room key. Its declared staleness bound is the same kind of bound as our revocation delay. |
| `identikey-protocol/docs/standards/identikey-capability-v1.md` [read: §1, §8] | Capability tokens in Biscuit format, bound to the holder's key. | A possible later replacement for the relay token. It puts revocation sets out of scope ("TTL + authority epoch cover the common case"), so it brings no revocation mechanism. |
| `recrypt/docs/decisions/2026-08-04-capability-tokens-and-field-scoped-recryption.md` [read] | A decision that key rotation is the primary way access ends, and that revocation lists are rejected as the primary mechanism because propagating them is an availability dependency. It keeps "storage-auth refusal" as a second layer where data is fetched through the hosted service, and names as a reason to reopen: data that "is not fetched through us". | **It agrees with this proposal's position**: the key change is the real guarantee, the relay list is the second layer for traffic that passes through us, and the list gives nothing for ciphertext obtained elsewhere. |
| `recrypt/crates/recrypt-storage-auth/src/keyspace.rs` [read: `RotationMode`] | Code for stored-data keyspaces with rotation modes `Additive`, `Hygiene`, `Revoke { removed }` (remove and rekey) and `Burn { removed }` (remove and destroy old epoch keys). | The names map onto the two transitions: `Revoke` is close to overlap, `Burn` to cut. It manages keys for stored data, not a live call, and is not reusable as it is. |
| `recrypt` proxy re-encryption [read: `docs/threat-model.md`] | A proxy holds per-recipient recryption keys. "Revocation is a DELETE at the proxy", and the document states it is eventually consistent. | Could one day deliver room keys without the owner being connected. It adds a server to every key change and is not needed for calls. |
| `identikey-core` [read: `openspec/specs/guild-keyspaces/spec.md` lines 142-157; file names elsewhere] | Device revocation that leads to a member's key rotation and then a rewrap; the OIDC provider; managed custody. | About identity and devices. Relevant when IdentiKey identities replace labels. |
| `threshold-crypto`, `ikey-docs`, `identikey-handbook` | A 2024 threshold-decryption demo, an older documentation site, and user-facing notes. A search found no revocation material. | No. |

Conclusion: IdentiKey has the right model written down and no component that can be dropped in today. The interface above is shaped so that the keyspace and group standards can sit behind it when they have implementations.

---

## 9. What the user sees

The wording is a proposal for `mjolnir-rurh.5`, which owns the page text. No message names a key number.

**In both modes.**

| When | Who | Text |
|---|---|---|
| The owner removes someone, relay confirmed | Owner | "Bob was disconnected from this call." |
| The owner removes someone, relay not confirmed | Owner | "Bob is not yet blocked at the relay. Run `mj relay revoke …` to disconnect him." |
| A page is removed | That person | "The host removed you from this call." |
| The relay refuses a page | That person | "The relay is refusing this device. If the host removed you, ask them for a new invite. Trying again…" |
| The owner's page was reloaded | Owner | "This page can no longer change the room key. To remove someone now, disconnect them with `mj relay revoke`, or end the call and start a new one." |

**Overlap (default).**

| When | Who | Text |
|---|---|---|
| During the overlap | Everyone | A small mark beside the lock: "Room key is changing. This finishes in 24 s." Nothing else changes; audio and video continue. |
| During the overlap | Owner | "Until the change finishes, what people say can still be read with the old key by someone who can obtain the encrypted stream. 3 of 4 people have moved to the new key. Carol is still on the old one." |
| The overlap is over | Everyone | The mark disappears. The owner sees "Room key changed." |
| A participant cannot start their new stream | That person and the owner | "Still using the old room key. Trying again." The owner also sees a button: "Cut over now". |
| A label did not move within `RETAIN_MS` | Others | On that tile: "Waiting for Carol to pick up the new room key." |

**Cut (strict).**

| When | Who | Text |
|---|---|---|
| Before the owner confirms | Owner | "Everyone switches to a new key at once. People may lose each other's audio and video for a moment. It comes back by itself." |
| While a page is cutting over | That person | "Securing the call…" until its new stream is announced |
| A label not yet accepted | Others | On that tile: "Catching up to the new room key." |
| A participant is behind | That person | "Getting the new room key…" |

**First release (relay removal only).** The owner's confirmation says exactly what the action does: "This disconnects Bob at the relay. It does not change the room's key. If Bob must not be able to read anything said from now on, even if he gets hold of the encrypted stream, end this call and start a new one."

---

## 10. First release, and the build plan

### 10.1 The smallest part that is safe to ship

**Release 1: removal by relay revocation. No key change.** Removal is **in**, as a relay-enforced disconnect with the wording of section 9. Changing the key during a call is **out**.

Why this cut:

- **It cannot hurt anyone else's call.** It touches only the removed label's sessions. None of the liveness invariants can fail, because no page protocol changes.
- **Its guarantee can be said in one sentence** (7.6), and the owner's text says what it does not do.
- **Every later mode needs it.** The overlap mode's exposure through our relay is bounded by it.
- **It is small**: one endpoint and a list in the controller, one loader and one index in the relay, one CLI command, one page state.
- **The alternative is worse on both sides.** Shipping protected rooms with no removal at all leaves the owner nothing but ending the call. Shipping the key change first means the invite change, envelopes, two streams per sender, two readers per label and the handover all become release blockers, and several parts rest on assumptions not yet tested (section 13).

What release 1 does not give: a removed member who obtains the encrypted stream another way can read the rest of the call. The owner's choice at that point is to end the call and start a new one, and the page says so.

The transport work on subscriptions and request storms (rounds 1 and 2, sections 5 to 7 of round 2) is separate, is being changed by another agent now, and is needed for plain joins whether or not any of this ships. This document does not redesign it. The key-change releases below depend on its result, because every new stream is a join for every reader.

### 10.2 Slices

Rules for every slice, taken from both reviews: a test that proves a defect is gone must first be shown red, either on today's code or on a named mutant of the finished code, and a compile failure for a missing symbol does not count as red. A test that guards existing behaviour names the mutant that turns it red. Every slice reports the number of tests executed per file. Browser runs record only allow-listed counter events, never a whole console, because consoles can carry credentials. No test turns a measured time into a product promise.

**Release 1.**

| Slice | Builds | Its tests |
|---|---|---|
| **V1. Controller list** | Endpoints, stored list, expiry, bounds, atomic write, mint refusal (7.3, 7.4) | Caller rule: a user who does not own the root is refused. An entry expires at the stated second. The 65th entry in a room is refused and changes nothing. The list survives a controller restart. A reader of the file during a write never sees a partial file. The mint refuses a revoked label and admits it again after `DELETE` or expiry. Mutants: expiry never applied; mint check removed. |
| **V2. Relay enforcement** | Loader, hash file, admission refusal, session index, ending sessions on both transports (7.4, 7.5) | Against a disposable relay on loopback, never production. A new session with a revoked label is refused. A live WebTransport session is ended within a bound fixed before the run. The same for a live Iroh session. A session of another label in the same room keeps flowing, by frame counters. A session of the same label in another room is untouched. An unreadable file keeps the last list. A relay restart reads the list before it admits anyone. Red on today's relay: the live session survives until expiry (F10). Mutant: index keyed by label without root. |
| **V3. CLI, page state, end-to-end** | The three `mj relay` commands; the "relay refuses this device" state with capped retry | Chromium and Firefox, three participants: revoke one; the other two keep presenting each other's audio and video through the whole run; the removed page shows the state and receives nothing more, with a positive control showing it was receiving before; `unrevoke` brings the removed page back with no reload and no new invite. |

**Release 2: key change by overlap.** Depends on the transport plan being settled.

| Slice | Builds | Its tests |
|---|---|---|
| **K1. Provider and envelope** | The interface of section 8; invite version 2; the first provider. No transport. | Fixed vectors for seal and open. Every refusal: bad signature, wrong root, generation not greater, slot of another label, truncated bytes, more than 64 slots, over 16 384 bytes. A removed label gets `removed` only from an authentic envelope. A second provider written for the tests (a trivial one) passes the same call-code tests, which shows the seam is real. Mutants: signature not checked; header not bound into the slot. |
| **K2. Envelope in the room** | Publish, republish, watch, fetch (5.3) | On the pinned in-memory transport: a page that joins after the owner left gets the envelope from another participant. A forged envelope on someone's `~keys` path changes nothing. A replayed older envelope changes nothing. Today's media code ignores the `~keys` path. A page two changes behind installs the newest directly. |
| **K3. Sender** | One capture and encoder set feeding up to two streams; the overlap clock; fence, finish, bounded settle; unlimited start retry (5.5, 5.8) | Each frame carries a marker, so a test can say which generation sealed it. No old-key ciphertext is written after the end time; calls begun after it are at most one per old track (5.9). The end time is written once and survives a reconnect. A new stream that never starts leaves the old one running and never ends the session. A third generation during an overlap fences the oldest at once. A stalled finish is aborted at `RETIRE_SETTLE_MS`. The page's own new stream is not mistaken for another tab taking over. Mutants: clock started at install instead of announcement; fence by timer only. |
| **K4. Receiver** | Two readers per label, one presenter per label, handover, retention, shared probe gate (5.7) | A label already on the new key before this page installed is accepted without a new announcement. Handover with no next frame, with audio only, and with an invalid first snapshot. No old-key media of a label is presented after its handover or after `RETAIN_MS`, including when the tab was hidden across the deadline. A removed label's buffered audio is dropped at install. A stale detach cannot remove the newer stream's picture. One probe at a time and twelve starts a minute across both readers. A distinct holder of the old key cannot get a forged stream presented once the label handed over. |
| **K5. Session and page** | The state table of section 6, the texts of section 9, the owner's remove action and receipt paste | Every state has a test that enters it and a test that leaves it without input. Every row of 5.8. The owner's page after reload shows the cannot-change-key text and joins nothing. |
| **K6. Browser acceptance** | A fixture through a real relay build, on the candidate page artifact | A list of runs frozen before the first run, in Chromium and Firefox. Removal with three participants: the two who remain present each other's audio and video in every sampling interval across the whole change, by markers; the removed one presents nothing sealed only under the new key. A participant disconnected across the change returns and recovers with no input. A participant disconnected across two changes does the same. The owner leaves right after publishing and the change still completes. One run with a hidden tab across the overlap end. |

**Release 3: the cut transition.**

| Slice | Builds | Its tests |
|---|---|---|
| **S1. Cut** | Stop feeding, wait, fence (5.6); readers drop the old key at install | With markers: no frame captured after install is sealed under the old key. With every write settled inside `QUIESCE_MS`: zero old-key encryptions begin after the fence. With one write held past it: the fence still happens, the late call's output is not written, and the report says so. A held key derivation, a held encryption, several groups queued on one track, the manifest. A sender whose new stream fails is silent, retries, and recovers with no input. |
| **S2. Browser acceptance** | The K6 fixture with `cut` | The same recovery runs. The measured mutual gap is recorded and not promised. An overlap in progress is converted by a `cut` envelope. |

**Later: an IdentiKey provider**, behind the interface of section 8, when the keyspace and group standards have implementations.

---

## 11. Every finding of both reviews

"Transport track" means the subscription and request-storm work that another agent is changing now and that this document does not redesign.

### 11.1 Round 1 review

| # | Finding | Status under this design |
|---|---|---|
| 1 (P0) | Adoption can come before the last old-key seal by an unbounded time | **Overlap: no longer a defect, by the owner's direction.** Old-key use after the page has the new key is intended and bounded: `OVERLAP_MS` after the new stream is announced. If the new stream cannot start, the old one continues and is shown as such, and the owner can cut. **Cut: resolved.** The fence does not depend on the new stream (5.6). |
| 2 | A second publisher displaces its own source | **Resolved by rule, proof open.** One capture and encoder set feeds up to two streams (5.5). That two bridges can read one local broadcast at once is assumption A6. |
| 3 | Token admission, custody and replacement are not atomic | **No longer applies.** A key change carries no token and is not pasted. An envelope is installed whole or ignored (5.2). |
| 4 | A replacement can miss a peer that already switched | **Resolved by rule.** A reader for the new generation starts from the set already announced (5.7). Test in K4. |
| 5 | Retained authority has no reliable end | **Resolved by rule, one part open.** Retention ends at handover or at a deadline written once, and selection is frozen (5.7). Enforcing the deadline in a suspended tab is assumption A11. The cut has no retention. |
| 6 | Two mirror names do not isolate two players | **Resolved by rule.** One presenter per label; detach names its stream (5.7). Test in K4. |
| 7 | Shared timestamps still allow concurrent probes | **Resolved in round 2**, which its review accepted. Carried unchanged. |
| 8 | Rejoin can leave the old tab publishing | **No longer applies.** There is no replacement link to rejoin with. A second tab of one label is today's supersession, and an old tab that holds the invite installs new keys like any page. The `close_old_tab` requirement needs removing from the spec (section 12). |
| 9 | Owner completion lacks an issuance and recovery contract | **No longer applies as a gate.** Nothing waits on completion. What remains is a display for the owner, which shows unknown after a reload. No same-label re-mint is needed, since the token is untouched. |
| 10 | A descending fill exists; a walk on every join is unproved | **Still open, transport track.** This design adds only that each key change makes every reader join one new stream per sender. |
| 11 | A relative range bounds the local window only; a missing API | **Still open, transport track.** |
| 12 | Finish is possible but is queued | **Resolved by rule.** Group abort and a finish request at the fence, observed separately, with a bounded settle and then abort (5.5). The abort in the stalled case is decision D7. |
| 13 | A shorter transport delay can discard evidence C2 and C5 need | **Still open, transport track.** |
| 14 | Acceptance can pass without demonstrating C4, I1 or I3 | **Partly no longer applies, partly carried.** I1, the paste handoff of a replacement, is not used for key changes any more. The review's rules (markers, positive controls, sustained media, counts, frozen run lists, sanitized receipts, Firefox in the same runs) are the rules of 10.2. Open until the tests exist. |
| 15 (P2) | The slice graph and runner omit work | **Partly resolved elsewhere.** Commit `f356d525` is titled "test(call): run every test file and check executed counts" [read: the commit subject only]. File ownership per slice is to be frozen when a slice starts. |

### 11.2 Round 2 review

| # | Finding | Status under this design |
|---|---|---|
| 1 (P0) | A WebCrypto call under the old key can begin after the fence | **Answered in 5.9.** Overlap: harmless within the stated bound, because the output is never written and the claim is stated on ciphertext written. Cut: closed for the normal case by waiting before the fence; the abnormal case is reported; the wording needs approval (D6). |
| 2 | A queued finish can leave tracks and references open for good | **Resolved by rule.** Every creation and write is registered, the settle is bounded by `RETIRE_SETTLE_MS`, then abort and withdraw. Relaxing "finish" in the stalled case is D7. |
| 3 | A pending generation can already be publishing | **Carried as a requirement on K3.** Each start attempt has an identity checked in the same task as its announcement, at most two generations are sealed, and a stale attempt is retired on arrival. Retries are unlimited with a capped delay, so the contradictory attempt counts of round 2 are gone. |
| 4 | Staging, refresh and reconnect disagree about what is current | **Mostly no longer applies.** There is no staging and no token in a key change. What remains is that the key state is independent of the connection (5.8, last row), tested in K3 and K5. |
| 5 | Amendment AM-1 changes more than ordering | **AM-1 is withdrawn.** A new amendment replaces the removal requirement and its scenarios together, with design D5 and the C4 task line (section 12). |
| 6 | Reconciliation and presentation need subscription identity | **Carried as a requirement on K4**: exact reader and stream identity on every callback, attach and detach both guarded, mirror paths separated per generation. |
| 7 | Acceptance, media availability and retained authority end differently | **Resolved by rule.** Authority changes at authentication; presentation changes at first media or `HANDOVER_MS`; the waiting state is tracked apart from the readers (5.7). |
| 8 | Completion counts the wrong roster | **No longer applies as a gate.** See round 1 finding 9. |
| 9 | The lite-06 wire and the S0 measurement support narrower claims | **Still open, transport track.** |
| 10 | The subscription plan can suppress evidence needed for recovery | **Still open, transport track.** |
| 11 | The relay-hop measurement cannot count both hops from the endpoints | **Still open, transport track.** |
| 12 | Three repetitions do not define a finite matrix | **Still open, transport track.** Its principle, a run list frozen before running, is adopted in K6. |
| 13 | Two tests cannot pass as specified; replay of cached media under the new key | **First part: transport track. Second part: decided here.** A new stream may begin with the group currently being encoded. Its readers hold the new key, so they are members, and nothing reaches anyone who should not have it. Marker correlation is in K3. |
| 14 | The test index names tests without enforceable observations | **Carried as rules in 10.2.** The table of clauses must be rewritten against the amended requirement. Open. |
| 15 (P2) | Red evidence is narrower than the table claims | **Adopted as a rule** (10.2): red on existing behaviour or on a named mutant, kept apart. |
| 16 (P2) | Disjoint paths still leave gaps in the build order | **Open.** The plan here is by slice and dependency. File ownership and frozen interface types are owed when the build starts. |
| 17 | A transport-only cut needs its own release gate | **The first release here is a different cut** (10.1), with its own gate in V1 to V3. The transport change keeps its own gate on its own track. Links that carry a generation above 1 or a removed list keep today's behaviour until invite version 2 ships. |

---

## 12. What must change in accepted text, and decisions for the owner

### 12.1 Accepted text this design replaces

The owner's direction of 2026-12-26 conflicts with accepted sentences. They must be amended together, as round 2's review asked, and the amendment needs a fresh review before any code.

- **Spec, "Removal retires old publication immediately"** [read: `specs/call-e2ee/spec.md`, that requirement and its three scenarios]. "Old credentials SHALL NOT be used to produce after adoption" becomes the two stop rules of section 3. "The owner SHALL deliver a replacement credential" by invite becomes delivery by envelope. The ten-minute retention becomes `RETAIN_MS`, at most ten minutes. `close_old_tab`, `removal_pending` and `removal_completion_unknown` are removed. The scenario "a reader without kid 2 loses alice's media for as long as delivery takes, even minutes" is removed.
- **Design D5** [read], which was written for hand delivery ("Ten minutes allows hand delivery taking minutes").
- **Design D3 and the invite format**: version 2 with `w` and `ok`.
- **Tasks, the C4 line and I1.** I1 tested pasting a replacement into an open page. The paste entry remains for token refresh only.
- **The owner's answer 5 of 2026-11-24** ("paste a replacement per-guest invite into the open page, rejoin as fallback") is superseded for key changes.

### 12.2 Decisions

| # | Decision | Recommendation |
|---|---|---|
| D1 | Approve the two transitions and their stop rules (section 3) in place of "no production after adoption". | Approve. It is the owner's direction written as rules. |
| D2 | First release: relay removal without a key change (10.1), or hold removal until the overlap mode exists. | Ship relay removal first, with the stated wording. |
| D3 | Deliver new keys inside the room, with invite version 2 (5.1 to 5.3), in place of pasted replacement links. | Approve. Without it L3 cannot hold. |
| D4 | A relay that starts and cannot read the revocation file: run with the last list or an empty one and raise an alarm, or refuse all sessions. | Run and alarm. |
| D5 | Keep a revocation entry until it expires, or clear it when the key change completes. | Keep it (7.7). |
| D6 | The strict claim: stated on ciphertext written, with wait-then-fence and a reported exception (5.9 option A), or carry a patch on the pinned library (option B). | Option A now. Option B later if the reported exception is ever seen. |
| D7 | When an old track cannot finish within `RETIRE_SETTLE_MS`: abort it, or leave it open and fenced for the rest of the call as round 2 proposed. | Abort it. Nothing should stay stuck. |
| D8 | Defaults: `OVERLAP_MS` 30 s, `RETAIN_MS` 120 s, `HANDOVER_MS` 2 s, `QUIESCE_MS` 250 ms, `STRICT_PREPARE_MS` 0. | As listed, and confirm `OVERLAP_MS` by measurement (A10). The worst gap recorded in the earlier rekey logs was 25.6 s on a loaded host, which 30 s covers. |
| D9 | Who picks the transition: a room default set at call start, which the owner may raise to `cut` for one change but not lower. | Approve. It gives the owner the stricter tool at the moment it matters. |
| D10 | Should the owner's page keep its ability to change keys across a reload? Today it cannot (F18), so after a reload removal is by relay only. | Leave as it is for now. Persisting the owner's keys is a separate custody decision. |

---

## 13. What I read, and what I could not verify

**Read in full:** both earlier proposals and both reviews; `tasks.md`; the removal and persistence requirements of the spec; design D5; `lib/mjolnir/relay/mint.ex`; `relay/src/moq_session.rs`; in the pin, `e2ee/src/key.ts`, `group.ts`, `generation-internal.ts`, `credential.ts`, `epoch.ts`, `limits.ts`; in `cc/call/`, `credential.ts`, `invite.ts`, `owner-invites.ts`, `owner-token.ts`, `admission.ts`.

**Read in part:** `relay/src/lib.rs` (verification, grants, both admission functions, the Iroh policy), `relay/src/main.rs` (admission wiring and the key watcher), `relay/src/iroh_sessions.rs` (the run loop), `rs/moq-auth/src/lease.rs` (to line 350), `rs/moq-auth/src/claims.rs` (the claims type), `rs/moq-relay/src/auth.rs` (`Lease::ended` and the error mapping), `rs/moq-relay/src/connection.rs` (the select around line 436), `cc/call/session.ts` (the announcement feed), `cc/page/ports.ts` (the reader factory), `cc/page/call-session.ts` (the head), `cc/bridge.ts` (the header and limits), and the IdentiKey passages named in 8.1.

**Not read:** the body of `cc/bridge.ts`, `cc/reader-policy.ts`, `cc/owned-reader.ts`, `cc/manifest.ts`, every test file, `relay/src/edge.rs`, `enforce.rs`, `owner_book.rs`, `admission.rs` beyond its outline, the content of the carry patches, the S0 finding, and the rest of `design.md` and the spec.

| # | Assumption | How to verify |
|---|---|---|
| A1 | The relay we build, with its carry patches, still aborts a session when its lease ends (F9, F13). | Materialize the tree with `relay/moq-carry.sh`, read the patched `connection.rs`, then run the V2 test. |
| A2 | Giving each session a lease with a producer, in place of the fixed one, does not change session accounting or the owner book. | Read `relay/src/enforce.rs` and `owner_book.rs`; run the relay's existing tests with the change. |
| A3 | Sessions that the edge gateway opens for WHIP and WHEP pass through the same admission, so a revocation ends them too. | Read `relay/src/edge.rs`; one V2 test through the gateway. |
| A4 | The relay accepts a four-segment path containing `~keys` under a participant's publish grant, and nothing else in the relay or the gateway counts such a broadcast as a participant. | Read the relay's path rules and `roster.rs`; one K2 run through a real relay. The `~open` root shows `~` is legal in a root, which is not the same thing. |
| A5 | The browsers we target can verify an Ed25519 signature in WebCrypto and can unwrap a key directly into a non-extractable HKDF handle. | A feature test in Chromium and Firefox at the tested versions. If Ed25519 is missing, ECDSA P-256 with a longer key field. |
| A6 | Two encrypting bridges can read one local plaintext broadcast at the same time without disturbing each other. | A pinned test with two generations and frame markers (K3). |
| A7 | The pinned group writer drops the output of an encryption whose group was aborted while it ran. I read the check at `group.ts:78-80`; no test of ours observes it for a call that begins after the abort. | The held-key and held-encryption tests in K3 and S1. |
| A8 | The bridge can register every write and every track still being created, so that waiting covers all of them. | Read `cc/bridge.ts` in full; the S1 tests with late-created tracks. |
| A9 | An envelope reaches a connected page in about a second. | Measure in K2 through a real relay. Recorded, not promised. |
| A10 | 30 s is long enough for readers to accept a new stream under load. | Measure handover times in K6, including under CPU limit. |
| A11 | The either-clock check stops old-key sealing and old-key presentation at the deadline in a hidden or suspended tab. | The hidden-tab runs in K4 and K6, with output measured across the deadline. |
| A12 | The controller can write a file the relay process can read at the proposed path, and both use the same clock. | Check the relay unit's user and the directory's mode on the host. Read-only. |
| A13 | There is one relay node. With several, each needs the list. | Read the cluster configuration of the deployed relay. |
| A14 | The revoke endpoint can reuse the mint's rule for who owns a root. | Read `Mjolnir.Deploy.Owner.mint_owner/1`. |
| A15 | No path other than the mint issues relay tokens. I searched `lib/` only. | Search the gateway and the guest agent for the mint key and for token signing. |
| A16 | The relay pulls a track from a publisher only while someone subscribes, so two streams cost double upload only while both are being read. | Measure upload in K3 with zero, one and two subscribers per stream. |
| A17 | The transport plan will bound the requests a new stream causes. Every key change depends on it. | The transport track's own result. |
| A18 | A page can tell "the relay refuses my token" from other connection failures well enough to show the right text. The pin maps a revoked lease to `Unauthorized` [read: `rs/moq-relay/src/auth.rs:604-610`]; what the browser client surfaces is not read. | Read the pinned JavaScript connection error path; the V3 run. |
