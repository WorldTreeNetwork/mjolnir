# C2 session repair review — c1361949

**Verdict: accept the narrow repair of R1/R2 from review 5a026579.** No blocking defect found in the reviewed delta. This accepts typed session-error dispatch and the retire evidence helper; it does not accept all C2, authorize shipping, or close mjolnir-rurh.9.8. The earlier narrow Chromium lite-06 observation remains accepted on its original evidence. Actual browser execution has NOT been repeated on repaired code.

Reviewed against `5a026579`: `clients/call-crypto`, the prior browser integration review, .9.8, retained red/green logs and the parent finding. Review checkout HEAD was `4ebf9b69`; its call-crypto files have no delta from `c1361949`. Unrelated intervening CI changes are outside this review.

## Dispatch, state and teardown

`bridge.ts` changes only the central `#trackFailed` entry: it rejects ended sessions, a closed bridge and stale handles before classification. Only pinned `NetErrors.Session`, or `NetErrors.Stream` with `StreamCode.SessionClosed`, invokes `#endSession`. A numeric zero or matching message alone cannot enter this branch. Authentication, identity, unknown errors and Stream.Internal remain on the existing charged path. This statement concerns this dispatcher; the preexisting manifest receive path already treats non-auth transport failures as instance ends.

The existing end path invokes C1 instance pacing, emits one end, tears down the session, clears every owned retry timer, closes its ProtectedReader and kicks recovery. The synchronous teardown sets `ended` before closing readers, so subsequent callbacks cannot charge tracks or end the same session twice. Media open/receive and manifest restart-open catches reach the central dispatcher; their existing current-handle/owned-cancellation guards remain. Queued opens encounter the closed reader, and late opened readers are closed. `h.current` additionally prevents a retired handle's session-class error from ending a replacement session.

C1 and owned-reader files are unchanged. Six charged track restarts per rolling minute, instance probe limits/backoff, admission bounds, cryptographic pins and limits, replay-mark rules, generation ownership and exhaustion retention are not relaxed. Session teardown retains epoch mirrors, generation and exhaustion state. Authentication group failures still charge; exhausted group handling still stops the track and refuses reopening in the epoch.

## Regression evidence and its limits

The nine new rows passed independently: two actual pinned lite-06 connect/accept closes over an in-memory transport (natural scheduling and a 25 ms delayed manifest error), six typed open-dispatch controls, and recovery after an already-spent authentication retry. The latter checks the retained generation, mark, count and held mirror, then receives a frame written after reacceptance. Existing budget, teardown and stale-authority checks also passed below.

These are complementary tests, not a fresh end-to-end transport reconnect proof: S1 closes the actual pinned session; S2/S3 inject typed failures against the in-process origin fixture. S3 does not create a second real wire transport. Natural scheduling does not guarantee manifest-first ordering on every run; the delayed row deliberately exercises media-first delivery. This suffices for the narrow dispatcher repair, with fresh wire/browser recovery evidence still owed on .9.8.

Retained old-source log reports **5 pass / 4 fail against 304d0397**; the repaired full-script log reports **Node 126 / Bun 190 / strict TypeScript 6.0.3**, plus the helper unit. Those are retained parent results, not full-suite reruns by this reviewer. The strict TypeScript invocation still excludes browser/*.ts.

## Browser helper and trust

The driver captures the event offset immediately before retire and passes the last accepted epoch to `retiredAfter`. The helper requires both a new event and matching epoch. Its passing negative controls reject history even for the current epoch and a newly appended end for another epoch. The existing same-epoch reconnect condition remains part of the driver's final acceptance. The trust label/comment correctly disclose developer-mode plus SPKI bypass; they establish no normal certificate validation.

## Independent lightweight checks

All completed successfully locally:

- `scripts/pinned-deps.sh verify`: 1,379 files, moq pin 4a6f522483168ace392718d68b58a402533c897d.
- `bun test session-close.pinned.test.ts c2-errors.pinned.test.ts`: 17 passed, including all nine new rows and exhaustion/auth controls.
- `bun test bridge.pinned.test.ts --test-name-pattern 'B0[5789]'`: four passed (auth retention, teardown, six-restart ceiling, same-epoch retention).
- `bun test c2-review.pinned.test.ts --test-name-pattern 'V3|V7'`: three passed (owned teardown, in-flight open cancellation, no post-close mutations).
- `node --test --test-name-pattern 'I30|I45|C02|F04|F05' reader-policy.test.ts`: five passed (stale authority and retry exhaustion).
- `node --test browser/events.test.mjs`: one passed; `node --check browser/drive.mjs` and `bash -n browser/run.sh`: exit 0.

No source edits, Framework access, browser run, heavy job, subagents or issue closures. Existing untracked artifacts are untouched. Preserve separate gates for repaired-code browser recovery/retire, normal certificate trust, real camera/microphone and end-user integration, impairment/reordering, native H1/H2, Firefox publication, Firefox-to-native emitted-codec/decode I2, C3/C4 and full C5/full media acceptance. .9.7's earlier acceptance is unchanged.
