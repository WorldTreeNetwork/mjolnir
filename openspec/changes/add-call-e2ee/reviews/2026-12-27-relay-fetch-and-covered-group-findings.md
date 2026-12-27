# Relay FETCHes and "skipping covered group" on the call page: findings

Date: 2026-12-27. Bead `mjolnir-rurh.9.2.1`. Page build `97c932fb005241886828`, relay `media-relay.worldtree.network`.
Record under investigation: [`clients/call-crypto/logs/prod-call/2026-12-26.md`](../../../../clients/call-crypto/logs/prod-call/2026-12-26.md).
No product code, production setting or production state was changed.

## Answer

| # | Message | Cause | Verdict | Change |
|---|---|---|---|---|
| 1 | `skipping covered group: N -> M` | The sender closes audio group N only when frame N+1 exists. In Chromium the close of N is then usually read after the first data of N+1, and the player moves on without waiting for it. All of N was already delivered | **Harmless.** Not loss, not duplicates, not the read floor | None needed. Optional: quiet the log line |
| 2 | FETCHes that reach the sending page | The relay asks by itself, 30 s after an audio group reached it out of order. It asks for a key **between** two real groups, which never existed | **Wasteful, small.** A sign that the sender's path was disturbed 30 s earlier. Not loss | Relay: do not ask for a gap whose waiting time already equals the reader's limit |
| 3 | `not found: group N`, `signal is aborted without reason` | The two endings of the FETCHes in 2: the page answers that the key does not exist, or the relay withdraws the question first | **Harmless.** Nothing playable is refused | Goes away with 2 |

The bead's two guesses are both wrong for these calls. The warnings are not the new read floor at work, and the FETCHes are
not a walk from an unknown start of 0.

## How this was tested

Paths marked `pin:` are in the moq checkout at `4a6f522483168ace392718d68b58a402533c897d`. The relay is built from that
commit plus the two patches in `carry/`. They move line numbers in `lite/subscriber.rs`, `lite/publisher.rs` and
`model/track.rs`; numbers here are those of the unpatched pin. `miss.rs` and `ledger.rs` are not patched. The page's JavaScript is the plain pin.

- **Local rig (scratch, not committed).** A page made of the product's `EncryptBridge` and `DecryptBridge`, the pin's hang
  audio writer and reader, real Brave 158 and Firefox 161 (headless), and the real relay code through the `harness` binary described in
  [`c4-sm-prep.md`](../spikes/complete/c4-sm-prep.md) (sha256 `f89697dd…c7eda6`) with `moq_net=debug`. A local UDP forwarder
  between sender and relay adds delay, random loss or stalls. All traffic stayed on loopback.
- **Recorded production logs** in the repository.
- **Production relay journal**, read only, 2026-12-26 18:50 to 2026-12-27 00:40 UTC.

**What the production relay log can say.** 1,226 lines, none mentioning a fetch. The relay logs at info and above, and every FETCH line
is `debug`. So the production relay neither confirms nor contradicts items 2 and 3. They are explained from the source and the rig, and matched to
production by timing and wording.

## 1. `skipping covered group`

### Mechanism

- One 20 ms Opus frame is one group (`pin:js/publish/src/audio/encoder.ts:29,765-768`), and each group has its own QUIC stream.
- The writer closes group N when it opens group N+1 (`pin:js/hang/src/container/legacy.ts:166-175`). The end of N and the first
  data of N+1 therefore leave together, on two streams with no order between them. The bridge copies this shape: it finishes
  the encrypted group when the local one ends (`clients/call-crypto/bridge.ts:396-401`), and the receiving bridge finishes its
  local copy when the encrypted one ends (`bridge.ts:1127-1162`).
- The warning is at `pin:js/hang/src/container/consumer.ts:733-751`, line 745. It needs all three: everything received of the
  current group has been read, its end has not been seen, and its audio already reaches the start of the next group. The player then goes on to the
  next group. The audio length comes from the Opus packet itself, so there is nothing left in N to miss.
- Real loss takes a different path: `skipping missing groups`, `consumer.ts:965`, which also marks a loss. The covered path does not.

### Evidence

**Recorded calls.** Brave logged 2,911 lines against 5,781 decoded frames, and 2,712 against 5,660: about half of all frames,
while decoding stayed at 50 per second. Firefox logs it too, 37 and 18 times. It is a matter of rate, not of presence.

**Rig, 20 s, three runs each. Share of frames with the warning:**

| Sender → reader | Run 1 | Run 2 | Run 3 |
|---|---|---|---|
| Brave → Brave | 32.2% | 18.0% | 31.9% |
| Firefox → Brave | 5.8% | 17.5% | 6.7% |
| Brave → Firefox | 0 | 0 | 0 |
| Firefox → Firefox | 0 | 0.1% | 0 |

- Duplicate frames 0 and backward steps 0 in all twelve runs. No missing frame, except one `missing` in each Firefox → Firefox run.
- **Control.** With the sender closing each audio group at once instead of with the next frame, and nothing else changed, six Brave
  runs gave 0, 0, 0, 1, 0, 0 warnings in about 1,080 frames each.

**No second path.** The suspicion was a reader that sees groups both live and from elsewhere. It is ruled out: the
player reads one local track, N and M are different neighbouring groups, and no frame arrived twice.

### Proven and inferred

- **Proven:** the late close causes the warning; the reading browser decides the rate; no audio is lost.
- **Inferred:** why Chromium reports the end of a stream later than Firefox. In Brave the end was read about 0.5 ms after the next stream's data,
  which fits a separate message inside the browser. Not traced.
- The production rate (about 50%) is higher than the rig's (6 to 32%). The rig had no internet path; the difference was not studied.

### Verdict: harmless

The only cost is about 25 console lines a second, which hide useful ones.

### Recommended change: none now

If the noise matters, report it upstream and ask for `console.debug` on that line. One line, no behaviour change. Closing audio
groups at once also works, but it changes when every audio stream ends and has only been tried in this rig. The page has no way to
patch the pin's JavaScript today, so either change needs a pin update, a new artifact and its review. Do it with the next pin update, not alone.

## 2. FETCHes that reach the sending page

### Who asks

**The relay, for itself.** In every rig run the reading page sent the relay 0 FETCHes, while the relay sent the sender up to 8. That
agrees with production, where neither page opened a FETCH stream.

### Mechanism

1. Audio group keys are microseconds: 9,300,000, then 9,320,000. The relay cannot know that the 19,999 keys between them were never used.
   `moq-lite-06` has no field for it. The previous group's start is sent only from `moq-lite-07`
   (`pin:js/net/src/lite/group.ts` `#encode`, `lite/version.ts:737`).
2. When a group arrives above a missing one, the relay opens a gap and remembers the time. A late group that lands inside the gap
   splits it, and **both parts keep the old time** (`pin:rs/moq-net/src/ledger.rs:143-145`).
3. The relay waits 30 s before it calls a gap missing: the smaller of the page's 60 s (`bridge.ts:59`) and the track's 30 s maximum age
   (`model/track.rs:2701`, `ledger.rs:291`).
4. It then asks the sender for the newest key in the gap, unless the gap is already too old for the reader
   (`model/track/miss.rs:1073-1083`). Too old means either of two things (`model/track.rs:2249`):
   - the group just above the gap arrived 30 s ago or more; or
   - the newest media is 30 s or more ahead of it.
5. **The waiting time and the age limit are the same 30 s.** Normally a gap becomes missing and too old at the same moment, and
   nothing is asked. A question escapes only when both clocks are slightly behind: the group above the gap arrived *late*, and 30 s later the
   newest media is *also* behind, by about a frame or more.
6. The question is withdrawn as soon as either clock catches up (`miss.rs:1180-1209`, `lite/subscriber.rs:13177`).

### Evidence

Brave or Firefox sending, 35 ms delay each way unless stated, 75 to 87 s per run:

| Condition | FETCHes from relay to sender, per run |
|---|---|
| Clean, no delay | 0, 0, 0 |
| Delay only | 0, 0, 0 |
| Brave sending, 1% loss | 3, 1, 3 |
| Firefox sending, 1% loss | 0, 0 |
| One stream in 400 held back 300 or 1,000 ms, no loss | 0, 0, 0 |
| Sender's path stalled 250 ms in every 370 ms, no loss | 0, 0 |
| Stalls and held streams | **8**, 0 |
| Brave sending, 1% loss, sender declares its gaps locally (`appendGroup`) | 2, 3 |

All 20 questions share these properties:

- **The key is a real group's key minus 1**, for example 9,339,999. It was never produced.
- They came 30 s after a higher group had overtaken the late one: 30.00 to 30.01 s in 15 of them and 29.93 to 29.97 s in the five
  `appendGroup` ones, measured from when the relay served the higher group onward, which can be slightly after it arrived.
- The late group itself had been served less than 30 s before (29.84 to 29.99 s).
- Every one was withdrawn, 0.1 to 53 ms after it was asked.

**The burst of eight tests the rule by number.** Because of a stall, the newest group at the relay was 39,180,000 when the gap ran out. The
relay asked for 9,339,999, 9,319,999 and so on down to 9,199,999, which is 29.98 s behind. It did not ask for the next one, 9,179,999, which is 30.00 s behind,
although that group was late as well. When the stall ended 50 ms later and the media moved on, all eight were withdrawn.

**Match with production.** The record says bursts began about 30 s after joining. In the Firefox-owner run, the first `not found` is at 38.5 s
and the page joined at about 7.8 s. In the Brave-owner run the two
refusals came at 90 and 123 s, which would mean a disturbance at about 60 and 93 s. Nothing recorded can confirm that.

### Two predictions that failed

- I expected late groups alone to cause FETCHes. Held-back streams gave none. A second delay at the 30 s mark is needed too, which led to step 5.
- I expected `appendGroup`, which declares the gaps, to stop them. It did not, because `moq-lite-06` does not send the declaration.
  **Do not use it as the fix.**

### Proven and inferred

- **Proven in the rig:** the relay is the origin; the keys never existed; the 30 s timing; both clocks must be behind.
- **Inferred:** that production FETCHes are the same. The timing, the wording and the absence of page FETCHes agree, but the production log cannot show it and the
  test driver replaced the group numbers with `#`.
- **Inferred:** the size of larger bursts, up to 60 in a trial call. One late run of groups gives one question per group, and a longer delay lets the
  relay go on to the next lower key after each refusal. The source limits this for each gap to about how late its group was. No burst above 8 was reproduced.
- **Not explained:** why Firefox as sender gave none under loss, and why the second combined run gave none. The coincidence is rare and few runs were made.
- **Not covered:** the walk from an unknown start seen with the spike's reader in `c4-sm-prep.md`. It did not occur with the product bridges in these runs. It
  remains a separate, open matter.

### Verdict: wasteful, small

Each question costs one short stream. It cannot help playback: the key does not exist, and the audio around it is 30 s old. What it does show is that the sender's
path to the relay reordered or lost packets 30 s before. **The page's "stop on a sustained FETCH walk" rule stays valid:** a few
refusals about 30 s after a disturbance are normal, a continuing stream of them is not.

### Recommended change

**Relay, `model/track/miss.rs`, `judge`:** when the waiting time for a gap is at least the reader's age limit, give the gap up as stale instead of asking. Anything that
has waited that long is past the limit anyway; today only the few milliseconds between clocks let it through.

- **Size:** small, about ten lines and tests, as a third carry patch or upstream.
- **Risk:** low to medium. It must apply only to the relay's own questions, not to a FETCH a reader asked for, and not where the wait is shorter than the limit,
  where asking can still recover a group. It needs a relay review and a `deploy.sh --relay`.
- **Tests:** a late group plus a lagging edge at 30 s gives 0 FETCHes; an explicit FETCH is still forwarded; a wait shorter than the limit still asks.
- **Urgency:** low. Ship it with the next relay change.

This does not replace the opt-in subscription without speculative fills ("proposal option 3" in
[the repair review](2026-12-26-subscription-fix-repair-review.md)). That one would also cover the walk from an unknown start and the readers. If it is built for both hops first, this patch is unnecessary.

## 3. `fetch error`

### Mechanism

Both lines are the sending page's answer to the questions in item 2, printed at `pin:js/net/src/lite/publisher.ts:1255-1257`:

- **`not found: group N`** (`pin:js/net/src/error.ts:274`): the page looked and has no such key. This is the correct answer.
- **`signal is aborted without reason`**: the relay withdrew the question while the page was still looking. The page calls `left.abort()` with no reason when the
  FETCH stream is reset (`publisher.ts:1189-1191`), and the lookup fails with that signal's reason (`pin:js/net/src/track.ts:625`). The text is Chromium's
  default wording for an abort without one.

### Evidence

- `not found` was logged by the sending page in four of the six runs with relay FETCHes, always for such an in-between key. Not every question got a line.
- In the recorded calls: one on each page in the Brave-owner run; six on Brave and two on Firefox in the other.
- **The "aborted" wording was not reproduced** and is not in the recorded files. Its explanation comes from the source. It fits the relay withdrawing every question within
  53 ms, less than the 70 ms round trip in the rig.

### Verdict: harmless

`not found` would matter only for a key that was really produced. None of the refused keys in the rig was. Production group numbers were not kept, so there it is inferred.

### Recommended change: none of its own

It ends with the change in item 2. Giving `abort()` a reason such as "requester left" would make the line readable; suggest it upstream with item 1.

## Making production readable

Two gaps kept this from being settled on production directly.

1. **Relay: count its own FETCHes.** In `pin:rs/moq-net/src/lite/subscriber.rs`, `FillServeRun::new`, `fill.is_fetch()` already separates a forwarded FETCH from the relay's own
   (log point 5 in `c4-sm-prep.md` §4). Count both, with outcome (served, refused, withdrawn), and write one info line when the
   upstream subscription ends: `upstream fetches own=8 forwarded=0 served=0 refused=0 withdrawn=8`. No track or room name is needed. Small, low risk, same patch and deploy as item 2.
2. **Test driver: keep the end of the group number.** `clients/call-crypto/browser/prod-call/drive.mjs:76` replaces all numbers with `#`. Keeping the last five digits on `fetch error` lines
   is enough: `…19999` or `…39999` is an in-between key, `…20000` or `…40000` is a real audio group. Test tool only, a few minutes, no deploy. **Do this first:** the next production call would then confirm or refute item 2.

## Order of work

1. Test driver keeps the last digits of refused keys.
2. Relay counter line.
3. Relay gives up a gap whose wait equals the reader's limit.
4. Upstream: quieter `skipping covered group`, and a reason on the abort.

None of these blocks calls.

## Limits

- One Mac, headless browsers, loopback, synthetic audio. Few runs per condition; the counts show what can happen, not how often.
- Runs cut short by a network outage were discarded: `appendGroup` with Firefox sending has one full run (0 FETCHes) and is not in the table.
- The rig read audio. Video FETCHes were not provoked.
