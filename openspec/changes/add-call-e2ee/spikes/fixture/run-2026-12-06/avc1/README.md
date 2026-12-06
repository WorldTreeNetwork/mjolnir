# I2 run with the corrected selector (`CODEC=avc1`, b09196b0) — 2026-12-06, Framework

**Final RESULT `ok:true`** (`i2-avc1.log`, `mode:"i2native-final"`). This is a single run under the
parent's grant. **I2 is not closed**; it awaits parent review.

## Scope of this claim (read first)
- **Requested input:** the codec *prefix* `avc1`. It was requested by the fixture (`drive.mjs:116`,
  `i2-cross.sh` default, b09196b0) and is not evidence of anything. The codec below is the one
  observed in what was emitted.
- **What this shows:** Firefox 157 → native H.264, in this fixture, at 320×176, with a software
  encoder, under this pinned Hang/moq source.
- **What this does not show:**
  - "Default Firefox interop". Without a request, Hang's own order would try VP9 first.
  - Any product or mixed-room codec policy.
  - Hardware encode: every `prefer-hardware` H.264 probe was refused.
  - Native → browser.
  - Camera or microphone.
- **Trust:**
  - The browser hop used normal trust: pinned `serverCertificateHashes`, `TRUST=normal`, no
    `ignoreHTTPSErrors`.
  - The fixture's **native** client hop uses `tls.insecure=true` (`complete/common.rs` `client()`), so
    the normal-trust label does not extend to it.

## Identity
- **Slot:** claimed 06:59:47Z after a live free check (no cargo, rustc, browser, runner or vite; load
  0.11; 82 GB free), released 07:00:23Z. It covered one job, with no retry.
- **Source:** `~/c2-gate2/src`. Only `drive.mjs` and `i2-cross.sh` were replaced, with the b09196b0
  copies. Hashes:
  - originals: `pre-avc1-replaced.sha256`;
  - replacements: `pre-avc1-synced.sha256`, equal to the commit.
  - `diag.mjs`, `events.mjs`, `final-result.mjs`, `lib.sh` and `main.ts` equal 1dd7e54e.
  - Hang `encoder.ts` is `24a045d0…`, unchanged since the diagnostic run.
- **No Rust change and no rebuild.** The binary is `bin-diag/complete_cross` `2aecfac6…`, the same one
  as the diagnostic run. Carry 205fc771 and locks are unchanged.
- **Browser:** Firefox 157.0 (firefox-1555), Playwright 1.64.1, WebTransport with moq-lite-06.
- **Run:** id `94effc93107cac04d637e875fce3dfaa`, epoch `01a24a26-f642-72f8-afea-1082d38b8464`.

## Actual emitted codec, at each layer
- **Browser probes** (the diag wrapper on `VideoEncoder.isConfigSupported`):
  - `avc1.640028`, `avc1.4D401F` and `avc1.42E01E` under `prefer-hardware`: all **unsupported**.
  - The same three under `prefer-software`: supported.
  - Hang then skipped `avc1.640028` and `avc1.4D401F` (`moq-publish: skipping …: its encoder reorders
    frames despite realtime latency`, page warns).
- **Encoder actually configured** (encoder 0, the live one):

  ```
  {codec:"avc1.42E01E", width:320, height:176, framerate:30, bitrate:389604,
   bitrateMode:"constant", latencyMode:"realtime", hardwareAcceleration:"prefer-software",
   avc:{format:"annexb"}}
  ```

  It made 66 encodes (1 key, 24 delta outputs, 13,270 B). The output `decoderConfig.codec` is
  `avc1.42E01E`, with no description (Annex B). Encoders 1 to 6 are Hang's probe encoders, each closed.
- **Emitted catalog, decrypted and authenticated natively** (`progress.catalogs`):
  - `{sync, spike}`;
  - then `{sync, spike, video: {video: avc1.42E01E 320×176, 389604 b/s, 30 fps}}`.

  The catalog codec stage reads `codec:avc1.42E01E`. The browser-side `emittedCatalog` peek is `null`
  at collection (teardown), as in the diagnostic run, so the native decrypted copy is the authority.
- **Encrypted manifest:** names `catalog.json`, `video`, `data`, `audio`, with 5 groups and 5 frames
  decrypted.

## Native decode, bound to run, path and epoch
- **Discovery:** `announce:found` at 2008 ms with this run id, path and epoch.
- **Video:** first encrypted group (start 705180) and first decrypted frame (993 B) at 4607 ms.
  `player:first-decoded-video-frame` came at 4709 ms.
- **Counts:**
  - **video: 20 frames decoded** (`decodedFrames:20`, `distinctPixels:20`), from 22 frames decrypted
    in 1 group;
  - **audio:** 20 frames decoded, 37,776 samples.
- `codecError: null`, `readerTaskFailures: []`.

## Final health after cross joined
- `cross` exited 0 (`test cross … ok`, 6.62 s).
- `publisher.json`: `ok:true`, `final:true`, `failures:[]`, `refusedGroups:0`, `readerFailures:[]`.
- **Native publisher manifest starts:** …611, …612, …613, …616, strictly increasing.
- **Driver observation:** provisional, `observationOk:true`, path and epoch match.
- **Key leaks:** 0 in 306 requests.

## Errors kept visible (diagnostic wrappers on; nothing hidden)
- **`catalog:parse` ×1 `catalog has no video renditions`.** This is the first catalog (`{sync, spike}`),
  emitted before the encoder probe finished. The next catalog carries video.
- **`track:audio:frame` `old` ×38** of 39 audio groups. This is the same per-group pattern as the
  diagnostic run (2845 there). It is tolerated, and audio still decoded. Its meaning is still not
  investigated.
- **Browser `fetch error … not found: group N`:** none in this run. Cross ended after 6.6 s, and in the
  diagnostic run these accumulated over 60 s. **The absence here is not evidence that they are fixed.**
- **`publish error …`** (`error writing data` ×1, `remote error: 1` ×4) at teardown.
- **Page `pageerror`:** none. **`spawn error`:** none.

## Files
- `i2-avc1.log` contains the full driver output: the `DRIVER_OBSERVATION` with `publisherDiag`, which
  holds the console, probes, configures and encoders, and the final `RESULT`.
- Also: `i2-avc1-cross.log`, `i2-avc1-native-read-browser.json`, `i2-avc1-publisher.json`,
  `i2-avc1-driver-observation.json`, `i2-avc1-vite.log`, `pre-avc1-*.sha256`, and `SHA256`
  (verified after copy).
- **Secret scan:** the alice, bob and tap tokens, the relay.keys fragments, and private-key PEM/JWK
  markers. **0 hits.** The driver's `redact()` also ran over `publisherDiag`.
