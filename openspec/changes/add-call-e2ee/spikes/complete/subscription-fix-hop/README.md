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
- **Group before START** (after build only): the fixed bridge calls `Track.Subscriber.start()`. A wrap records when it resolves. A wrap of the reader's `runGroup` records when the first group of that subscription was handled. "Yes" when the group came first. The unchanged bridge never calls `start()`, so there the walk itself is the sign.
- **held:** every `SUBSCRIBE_START` is kept back in the reader page after it is decoded, until a group of its subscription has arrived. The release is that arrival, never a delay.

## Files

- `hop.ts`, `drive.mjs`, `batch.sh`, `summarize.py`: the page, the driver, the run list and the table maker. `drive.mjs` expects, beside its own directory, `before/www` and `after/www` (the two bundles) and `target/debug/harness`. `PW` names a `playwright-core` directory.
- `results/*.jsonl`: one line per join, all 62 joins that were counted (40 natural, 12 held, 10 quiet). Nine earlier trial joins, made while the page and driver were being written, are not kept. No token is in them.
- `results/summary.md`: `summarize.py` over those files.

The two `quiet2` runs were made after the others with a rebuilt page (one more publisher plan). The reader code is the same.

## Not done

No fault was injected, so no lost group. No instrumented relay: request totals only, as §3 of `c4-sm-prep.md` allows with the stock log. Safari was not tried. This is not slice S-M and no S-M cell is scored by it.
