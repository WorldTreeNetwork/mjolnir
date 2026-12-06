# C2 / mjolnir-rurh.9.10 — native publisher `Reuse` fix, controls, I2 attempt 5, browser vectors (2026-12-06, Framework)

**Slot.** Claimed 2026-12-06T06:24:11Z (`/tmp/mjC2-slot-taken`) after a live free check: no cargo, rustc,
browser or runner process; load 0.09; 83 GB free. One job at a time. The Framework had rebooted
(uptime 7.5 h), and `/tmp` (on disk) kept the toolchain, the shared target and the 2026-12-02 evidence.

**Source.** `~/c2-gate2/src` (the 2026-12-02 materialization of cea7541d + 544e0382) with six files
replaced. The originals are in `~/c2-gate2/pre-9.10/replaced.tar`
(`pre-9.10/replaced.sha256`, equal to HEAD 21341c49), and the replacements are in `pre-9.10/synced.sha256`.
The same path keeps the warm cargo build dir. Carry tree 205fc771 and the locks are unchanged.
Afterwards two comments changed (no code): `drive.mjs` (the Firefox gate comment) and
`i2-cross.sh` (the PWFF note). The committed hashes differ from `synced.sha256` for those two files only.

## 1. Diagnosis of the 2026-12-02 panic

- **Panic site.** `tests/../../complete/native.rs:44:58`, in the exact run source (sha256
  `edc425dd…` = manifest line 240). Line 44 is `manifest.append_group(stamp).unwrap()`.
  `protected.create_track` is line 41. The review's attribution to `create_track` does not match
  the source.
- **Track and generation.** The track is `bridge.tracks`, the fixture's protected manifest (a timed
  MILLI track). The generation is the run's single producing generation (`cred.produce()`, one per
  `publish_native`).
- **Mechanism.** Each listed track appended a manifest group stamped `Instant::now()`. moq-e2ee's
  `track::Producer::append_group` rescales the stamp to whole milliseconds and allocates it through
  `Claim::allocate`, which refuses any start not above the last allocated one (`Error::Reuse`).
  Listings arrive in a burst (`catalog.json`, `catalog`, `opus`, `video` within about 1 ms), so the
  second or third write asked for a start already used. That is the panic after `catalog` (attempts
  2 and 3) and after `opus` (attempt 4).
- **What it was not.** It was not a duplicate listing or a replacement: every listed name is
  distinct in the logs.
- **Consequence.** The listing task died, so later tracks (`video`) were never protected-published,
  and the panic was swallowed because the task was detached.
- **Evidence.** In the fixed clean control, the manifest starts are …306, …307, …308, …309. The
  clock bumped `last+1` for each listing, so the listings shared a millisecond.

## 2. Fix (fixture only; product bridge and C1 unchanged)

- **`ManifestClock`.** The start is `max(now_ms, last+1)`, the product rule (`bridge.ts` `#publish`).
  Every start is fresh. Nothing is rebound or reset, and a spent start stays refused (tested).
- **`TaskScope`.** Every publisher task is owned: listing, per-track forwarders and per-group copies.
  An `Err` or a panic is recorded as a failure, and cancellation is not. `close(bound)` aborts and
  joins within the bound, and a task that does not stop is itself a failure.
- **Media groups.** A start at or below one already sealed is refused and counted (`refusedGroups`,
  like the product's `group_refused`). Other errors fail the run.
- **`complete_cross`.**
  - It publishes `publisher.json` as soon as a failure appears (`final:false`), whether or not a
    browser ever announces.
  - The reader task is owned too.
  - Both scopes close (5 s bound) before the broadcast closes.
  - The final `publisher.json` is `final:true`, and the test fails on any failure.
- **`drive.mjs` (i2native).**
  - A publisher fault ends the wait.
  - The RESULT carries `nativePublisher`.
  - `publisherBrowser` is set at launch, which fixes the failed-RESULT Chromium label.
  - The content-key network check now also runs for the i2 modes, which previously skipped it.
- **`i2-cross.sh`.** It requires a final, clean `publisher.json` for this run.

## 3. Builds and focused tests

| Step | Result |
|---|---|
| `cargo test --locked --offline --features native-media --test complete_cross --no-run` (`build-910.log`) | rc=0, 10.1 s (warm). Binary `c0518d43b104021e6840a2d55b90b267d57c379a9309cce8d0d81643ef101b65` (`~/c2-gate2/bin-910/`) |
| Standalone `native::` (`tests-910.log`) | **11/11**: the 4 codec tests and 7 new tests (clock; a real moq-e2ee reproduction of the same-millisecond `Reuse`; back-to-back fresh starts with a spent start still refused; injected-panic negative control; nested error/panic; bounded close; refused-group report) |
| Standalone codec tests on the **2026-12-02 binary** `dc648192` (`codec-standalone-dc648192.log`) | **4/4**, a raw receipt for the earlier builder-reported claim |
| Fixture negative control: real `cross`, `E2EE_INJECT_PUBLISHER_FAULT=panic`, no browser (`ctl-910*.log`) | **FAILED as required**, rc=101. `publisher.json` was written immediately (`final:false`) and again at teardown (`ok:false`, `final:true`) |
| Fixture positive control: same, no fault | rc=0. `ok:true`, `refusedGroups:0`, 4 tracks listed with strictly increasing manifest starts |

Local (Mac): `scripts/test.sh` passes (126 node, 195 bun, 7 vectors, tsc strict 0), and
`events.test.mjs` passes 8/8, including the two new `publisherHealth` tests.

## 4. Firefox

- **firefox-1511 (148.0.2)** (`ffprobe-1511.log`): `isSecureContext` true and
  `typeof WebTransport === "function"`, with and without prefs. The 2026-12-02 statement that this
  build "exposes no WebTransport" is wrong. The attempt 3 and 4 refusal is the pinned `@moq/net`
  `isWebTransportUserAgentSupported`, which requires Firefox 153 or newer (the incoming-stream-limit fix).
- **Download (authorized, bounded, disposable).** The pinned Playwright is the moq workspace's
  `playwright-core` 1.64.1 (`bun.lock`). Its `browsers.json` lists firefox revision 1555, version
  157.0. It was installed with Playwright's own installer into `PLAYWRIGHT_BROWSERS_PATH=/tmp/mjC2-pwff/browsers`
  (`TMPDIR` inside it), with a 600 s bound (`pwff-1555-install.log`).
  - Source: official `https://cdn.playwright.dev/dbazure/download/playwright/builds/firefox/1555/firefox-ubuntu-24.04.zip`,
    HTTP 200, 116,377,639 bytes.
  - Integrity: Playwright 1.64.1 checks only the Content-Length size (code read), with no content
    hash, so the trust is HTTPS to the official CDN.
  - Recorded hashes: tree manifest `eb002216…` (44 files); `firefox/firefox` `1f637a7c…`;
    `libxul.so` `13290f66…`; `application.ini` Version 157.0, BuildID 20261002045259.
  - Disk use: 315 MB (83 GB free). No product dependency or system browser changed. No unrelated
    browser was killed.
- **firefox-1555 (157.0)** (`ffprobe-1555.log`): secure context, `WebTransport` is a function, and
  the UA passes the ≥153 gate.

## 5. I2 attempt 5 (Firefox 157 → native) — FAILED, stopped (no retry)

- **Preview tool.** `preview_status` returned `{"available":false,"visible":false,"tabId":null,…}`.
  The relay's QUIC is on the Framework's loopback, and the publisher must be Firefox. Framework-local
  Playwright was used.
- **Run.** `i2-cross.sh` with `TRUST=normal`, binary `c0518d43`, run id `90d48843…`
  (`i2-910.log`, `i2-910-cross.log`).
- **Worked:**
  - Firefox 157 connected over WebTransport with **pinned normal trust** and moq-lite-06.
  - It published `alice/<opaque>/01a24a0b-5b78-…`.
  - The native reader discovered that **exact path and epoch**.
  - The native publisher stayed clean (`publisher.json` `ok:true`, `final:true`).
  - Key leaks: 0 in 306 requests.
- **Failed.** The native result is `timeout: no decoded frames in 60 s`, with no authenticated
  catalog codec. The verdict is false: no decoded frames, no codec.
- **No codec claim is made** (the requested `h264` is not evidence).
- **Diagnostics so far:**
  - The Firefox page logged `spawn error Error`, a rejected `@moq/signals` effect. Its message is
    lost by the console capture.
  - It also logged `Using MediaStreamTrackProcessor polyfill`.
  - There were 314 `fetch error … not found: group N` lines on the late (audio) track.
  - A capability probe (`codecprobe-910.log`) shows Firefox 157 **does** offer WebCodecs
    `avc1.42e01f` and `avc1.640028` encoders and Opus, so "no H.264 encoder" is ruled out.
  - The cause is not established.
- **Next diagnostics** (not done; a new unit):
  - Capture the page's error objects (message and stack).
  - Make the native reader report partial progress on timeout: catalog codec or error, manifest
    names, frames.
- **Native trust hop.** The fixture's native client uses `tls.insecure=true`
  (`complete/common.rs` `client()`). The normal-trust label covers the browser hop only.

## 6. C5 shared vectors in browsers (`clients/call-crypto/browser/vectors/run-vectors.sh`)

- **Setup.** The pinned `@moq/e2ee/src/vectors.test.ts` runs **unmodified** in a page. A shim
  supplies `bun:test` (`test`, `expect().toBe()` as `Object.is`), and `Bun.file().json()` fetches the
  JSON and hashes its bytes in-page with `crypto.subtle`.
- **Inputs.** The pinned primitives come from `~/c2-proof/moq/js/e2ee/src` (tree `f1d27a7e…`),
  staged; the staged `vectors.test.ts` sha `dd3b0e63…` equals its source. Served from 127.0.0.1
  (a secure context).
- **Positive** (`vectors-browser-910-positive.log`, rc=0): Chromium 158.0.8127.107, Firefox 157.0
  and Firefox 148.0.2 each report the in-page JSON sha256
  `b3327368cd46a16aa23967b0290963cd6eaafc3715d29c96d7665839e1399f6f`, **7/7 tests, 182 expects**
  (the bun count).
- **Negative control** (`vectors-browser-910-negative.log`, rc=0 means detected): one hex digit of
  `groups[0].payload` was flipped in the staged copy. All three browsers report sha `737b1e15…`, and
  exactly `group vectors` fails (6/7).

## Not proven here

- I2 decode and codec (attempt 5 failed).
- Native → browser H1/H2 product directions.
- Full C2 and C5 beyond the rows above.
- C3/C4.
- Real camera and microphone.
- Production deploy.
