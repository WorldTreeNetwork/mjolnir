# Relay-hop check of the subscription fix (mjolnir-rurh.9.2)

Date: 2026-12-26. Design: [`proposal-2026-12-26-subscription-fix.md`](../../../proposal-2026-12-26-subscription-fix.md). Recipe: [`c4-sm-prep.md`](../c4-sm-prep.md). Not product code. Nothing here is built or run by `clients/call-crypto/scripts/test.sh`.

## What ran

Loopback only, on macOS (`aarch64-apple-darwin`). One relay process per join, with a key and certificate made for that join and deleted after it.

| Item | Value |
|---|---|
| Mjolnir revision | `c6c750eb` plus the working tree of this change |
| Trees | `native/mjolnir_relay` `a88ae8639fac8ff5472636856873d504f56e52c0`, `native/vendor` `3a758ccae617c8c58c515e8f2d6ab54ccd5231c2`, harness `f12257fb180be51a1dc6ce3c8db1d7793f8983cf` (the trees of `c4-sm-prep.md`) |
| moq carry | base `4a6f522483168ace392718d68b58a402533c897d`, accepted tree `414417c3…`, successor tree `205fc771098e7e2a73aac400d9466a9f7c6adf61`; `moq-carry.sh` passed every gate |
| Harness manifest and lock | `e79756f0…fc44`, `93754fa0…3efb`, unchanged by the build |
| Build | `cargo fetch --locked` (441 archives downloaded), then `cargo build --locked --bin harness`, `dev` profile, rustc 1.96.0, 1 min 50 s |
| Binary | `harness`, 128 353 848 bytes, sha256 `3699ec38435b0b62a1ab652381957cf2d2161c9b1d34999523d0af79870cc62f`. A `dev` binary embeds its build path, so this differs from the hash in `c4-sm-prep.md` |
| Relay log | `RUST_LOG=warn,moq_relay=info,moq_net=debug` |
| Browsers | Brave 158.1.100.62 (Chromium 158.0.8127.108) and stock Firefox 161.0.1, both headless, a new browser process per join, driven by `playwright-core` 1.61.1 |
| Page | `hop.ts`, bundled with `bun build --target=browser` against `clients/call-crypto/node_modules` (verified against the lock). Built twice: with `bridge.ts` and `owned-reader.ts` from `HEAD` (**before**) and from the working tree (**after**). Nothing else differs |

`hop.ts` runs the product `EncryptBridge` (publisher) and `DecryptBridge` (reader) over WebTransport, pinned by `serverCertificateHashes`, WebSocket off, `moq-lite-06` only. The publisher is always the working-tree build; the change does not touch the publishing side. Media is text frames: one group per second on `catalog.json` (ms keys 300, 1300, ...), `video` and `audio` (the same instants in µs), max age 30 s.

A join: start the relay, open the publisher, wait for two groups, open the reader, observe 6 s, close the reader, read the counts, stop the relay.

## Counters

- **Reader sent:** `Fetch.prototype.encode` in the reader page, one per FETCH stream.
- **Relay received / opened:** lines `lite::publisher: fetch started` and `lite::subscriber: fetch started` in the relay log.
- **Publisher received:** `Publisher.prototype.runFetch` in the publisher page.
- **Group callback before `start()` callback** (after build only; the summary's column of that name): the fixed bridge calls `Track.Subscriber.start()`. A wrap records when its promise resolves. A wrap of the reader's `runGroup` records when it was entered for the first group of that subscription. Both times are `performance.now()` rounded to whole milliseconds. "Yes" when the `runGroup` time is the smaller one; equal times count as "no". This is an observed order of two callbacks. It is not the order in which the library processed the group and `SUBSCRIBE_START`: `runGroup` can be entered before the subscription's TRACK_INFO is processed and before the group is registered, and in `results/natural-brave-after.jsonl` line 6 video's `runGroup` was entered at 73 ms while `start()` was first called at 74 ms. The unchanged bridge never calls `start()`, so there the walk itself is the sign.
- **held:** every `SUBSCRIBE_START` is kept back in the reader page after it is decoded. The hold is released in two steps: once a group of the first subscription has arrived, and again once a group of each of the four has arrived. Each step then waits a fixed 40 ms before it releases (`hop.ts:210` and `hop.ts:215`, the two `await sleep(40)`), so a release is an arrival plus 40 ms, twice in a join.

## Files

- `hop.ts`, `drive.mjs`, `batch.sh`, `summarize.py`: the page, the driver, the run list and the table maker. `drive.mjs` expects, beside its own directory, `before/www` and `after/www` (the two bundles) and `target/debug/harness`. `PW` names a `playwright-core` directory.
- `results/*.jsonl`: one line per join. 62 joins of the first run (40 natural, 12 held, 10 quiet); nine earlier trial joins, made while the page and driver were being written, are not kept. 16 joins of the repair run (`repair-*`, below); one trial join before them is not kept. No token is in them.
- `results/summary.md`: `summarize.py` over those files.

The two `quiet2` runs were made after the others with a rebuilt page (one more publisher plan). The reader code is the same.

## Repair run

After the review, the repaired reader (room under the reader cap, quiet rule, START deadline; design note §2.3 to §2.5) was run the same way on the same day: 5 natural joins and 3 held joins in each of Brave and Firefox, alternating, files `results/repair-natural-*.jsonl` and `results/repair-held-*.jsonl`. Differences from the table above:

| Item | Value |
|---|---|
| Mjolnir revision | `f975da28` plus the working tree of the repair |
| Page | `hop.ts` bundled against the working-tree `bridge.ts` and `owned-reader.ts`; bundle sha256 `94d1eaf3d5af2fc715d0b4bcf0fb7549b49bd8b992bfa63209e8ac4db1c3fe69`. In these files `variant` is `after`, which here means the repaired build |
| Binary | An existing `harness`, not rebuilt: 127 270 856 bytes, sha256 `f89697ddb89d54a8685684cf5bd059e0d1f9c7c59f286d9eba6a399ec2c7eda6`, the hash recorded in `c4-sm-prep.md`. That build was made offline, with the caveat stated there |

All 16 joins: 0 FETCHes at the reader, the relay (both hops) and the publisher; no page error; every track's mark at the last group written. The 6 s observation is shorter than the repair's two 10 s timers, so these joins do not exercise the quiet rule or the START deadline. They show that a join through the relay is unchanged by the repair.

## Run after the review of the repair

After the changes of design note §9 and §10 (START backoff, loss rule, rule checks on manifest groups, the retry owed across instances), the reader was run the same way on 2026-12-27 (UTC): 5 natural joins and 3 held joins in each of Brave and Firefox, files `results/review2-natural-*.jsonl` and `results/review2-held-*.jsonl`. Differences from the first table:

| Item | Value |
|---|---|
| Mjolnir revision | `bd050324` plus the working tree of that change (`cc/bridge.ts` and `cc/owned-reader.ts` as later committed) |
| Page | `hop.ts`, unchanged, bundled against the working-tree `bridge.ts` and `owned-reader.ts`; bundle sha256 `1efeed42d4b4b31369165c24d0f3fd07ffa0ae26ce9a1f9a436ffa52b9895dd8`. `variant` is `after` in these files too |
| Binary | The same existing `harness` as the repair run, sha256 `f89697ddb89d54a8685684cf5bd059e0d1f9c7c59f286d9eba6a399ec2c7eda6`, not rebuilt |
| Browsers | Brave with Chromium 159.0.8154.113, Firefox 161.0.1, headless, `playwright-core` 1.61.1 |

All 16 joins: 0 FETCHes at the reader, at the relay (received and opened) and at the publisher; no page error; in the held joins the oldest cached group of every track was delivered. The 5 natural Firefox joins reported 14 `frame_refused: too_old`, the same kind as the 13 of the repair run. One Firefox launch timed out before any join was made (second held round); that join was run again and is line 3 of `review2-held-firefox.jsonl`, numbered 2. The package's test runner was running on the same machine during that one join.

As in the repair run, 6 s of observation is shorter than every 10 s rule, and no fault is injected. These joins show that a join through the relay is unchanged. They do not exercise the START backoff, the loss rule or the owed retry.

## Not done

No fault was injected, so no lost group, no delayed first frame, no backlog behind a late START and no missing START. No instrumented relay: request totals only, as §3 of `c4-sm-prep.md` allows with the stock log. Safari was not tried. This is not slice S-M and no S-M cell is scored by it.
