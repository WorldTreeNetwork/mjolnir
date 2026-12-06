# I2 diagnostic attempt (single, instrumented) — 2026-12-06, Framework

This is a **diagnosis, not an acceptance run**. The run ends FAILED (`RESULT ok:false`, final exit 1), and
I2 decode and codec remain unproven. Attempt 5 (`../README.md` §5) also remains FAILED.

## Setup
- **Slot.** Claimed 2026-12-06T06:41:12Z after a live free check, released 06:56:54Z. Jobs in the
  slot: `diag-smoke` and this single attempt. Nothing was retried.
- **Binary.** `~/c2-gate2/bin-diag/complete_cross`, sha256 `2aecfac6…` (`../r1r2/bin-diag/SHA256`),
  built from 1dd7e54e (the R1/R2 fix and proof commit). Carry 205fc771 and locks are unchanged.
  ~~The source hashes match the commit.~~ **Corrected (review f62f189a):** 13 of the 14 entries in
  `../r1r2/pre-diag/synced.sha256` match 1dd7e54e. Its `scope.rs` entry (`9879223b…`) is the version
  before the callback-`Mutex` fix. The `scope.rs` the host consumed for this binary is `61383fa5…`;
  see `../r3/README.md` § Provenance.
- **Browser.** Firefox 157.0 (firefox-1555, the same disposable install as attempt 5), Playwright 1.64.1.
- **Trust.** `TRUST=normal`: pinned `serverCertificateHashes`, no `ignoreHTTPSErrors`. This covers the
  browser hop only. The fixture's **native** client uses `tls.insecure=true` (`complete/common.rs`
  `client()`).
- **Run id** `48aa26a4e9279e37947a4adf6299ba19`, epoch `01a24a22-88fb-…`. The page used the same
  `codec=h264` input as attempt 5. Nothing new was forced.

## Capture self-check (`diag-smoke.log`)
Firefox 157.0 and Chromium 158 both pass every check: spawn-error message and stack, the full cause
chain, unhandled rejection, a real VideoEncoder probe, configure and encode output, and redaction.

## Causal error (`i2-diag.log`, `DRIVER_OBSERVATION` → `steps.publisherDiag`)
`console.error("spawn error", Error)` at 541 ms, once:
- `name: Error`, `message: "no supported codec"`, no `cause`.
- Stack: `#bestCodec` ← `#runCodec` spawn ← `@moq/signals` `spawn` (`publish/src/video/encoder.ts`;
  Firefox reports the line numbers of the Vite-transformed module).

**Source path** (pinned `~/c2-proof/moq/js/publish/src/video/encoder.ts`, sha256 `24a045d0…`):
- Line 253: `required: user.codec ?? ""`. The page passes `config: { codec }` from `?codec=h264`
  (`browser/main.ts:99-100`; `drive.mjs:116` sets `CODEC || "h264"`).
- Line 951: `if (!codec.startsWith(target.required)) continue;` runs over the candidate lists, which
  hold full RFC 6381 strings only (`vp09.00.10.08`, `avc1.640028`, `avc1.4D401F`, `avc1.42E01E`,
  `av01…`, `hev1…`, `vp8`). Nothing starts with `"h264"`.
- Line 989: `throw new Error("no supported codec")`.

**Confirmed by what the encoder actually did** (the WebCodecs wrappers):
- VideoEncoder `id 0` was created at 486 ms with **0 `configure` calls, 0 encodes and 0 outputs**.
- **No `VideoEncoder.isConfigSupported` probe was ever made.** The candidate filter rejected every
  codec before any probe. This is why the supports probe from attempt 5 (`codecprobe-910.log`, H.264
  available) said nothing about what was emitted.
- Audio: Opus 48 kHz stereo at 64 kb/s was configured, with 2852 encodes and outputs.
- `emittedCatalog` from `publisher.broadcast.catalog.peek()` is `null` at collection (teardown).
  The emitted catalog is therefore taken from the native side's decrypted copy (below).
- Page `pageerror`: none.

## Native progress (`i2-diag-native-read-browser.json`; bound to run, path and epoch)
| Stage | ms |
|---|---|
| announce:found (this run, path and epoch) | 2021 |
| catalog / manifest subscribed | 2030 / 2032 |
| `catalog.json` first encrypted group, first decrypted frame (116 B) | 2039 |
| **track:video subscribed** — no group ever arrived | 2044 |
| data first decrypted frame | 2222 |
| audio first encrypted group, first decrypted frame | 5106 |

- **Manifest names:** `catalog.json`, `video`, `data`, `audio`. The manifest made 61 groups and 61
  decrypted frames.
- **Decrypted catalogs** (metadata only): `{sync, spike}`, then `{sync, spike, audio: opus 48000/2 64000}`.
  **Neither has a `video` section.** The `catalog:parse` error (2 of 2) is `catalog has no video renditions`.
- **Audio** decrypted 2845 frames in 2846 groups. **Data** decrypted 299.

## Classification
- **No encoded video.** The publisher never configured a video encoder. As a result, the catalog
  advertised no video, and the `video` track carried no group.
- **Not routing:** the exact path and epoch were discovered.
- **Not auth or decryption:** the manifest, catalog, data and audio all decrypted and authenticated.
- **Not catalog transport:** the catalog was received, decrypted and parsed. It simply has no video.
- **Not decode:** no video frame ever reached the decoder.
- **Publisher (native fixture side)** is clean: `publisher.json` `ok:true`, `final:true`, no failures, no
  reader failures. Key leaks: 0 in 306 requests.

## Separate controls (not the cause)
- **Browser `fetch error … not found: group N`**, 362 deduplicated hits, on the audio track only
  (`track=iuMb…`, the track published right after "audio started"). It appears in attempt 5 too
  (314 there). It does not touch video, which had no groups at all.
- **Native per-group `track:audio:frame` error `"old"`** (2845): each audio group delivers its frame and
  then ends with `old`. The fixture tolerates per-group frame errors, so audio still decrypted in full.
  Its meaning is not investigated here.
- **`publish error … remote error: 1`** on four tracks at about 60.5 s: teardown after the native timeout.

## Minimal next-fix proposal (proposal only; not applied)
- **Input change, fixture only.** Pass an RFC 6381 *prefix* that Hang's filter can match. `CODEC=avc1`
  selects the H.264 candidates (`avc1.640028`, then `4D401F`, then `42E01E`) and, per candidate,
  keeps Hang's own `isConfigSupported`, quantizer and encoder probes. That is the smallest change and
  touches no product, C1 or Hang code.
  - Set the `drive.mjs:116` default to `avc1`.
  - Optionally reject `h264`/`h265`/`vp9` in `main.ts` with a clear error rather than let Hang throw.
- **Acceptance stays evidence-based.** The I2 verdict must still come from the authenticated
  decrypted catalog codec (e.g. `avc1.42E01E`) plus ≥10 native decoded frames. It must not come from
  the requested prefix.
- **Alternative.** Omit the codec (`required = ""`) and let Hang choose. That is a codec-policy choice
  (VP9 hardware first), so it belongs to the parent, not to this unit.

## Files
`i2-diag.log` (driver, observation, final RESULT), `i2-diag-cross.log`, `i2-diag-native-read-browser.json`,
`i2-diag-publisher.json`, `i2-diag-driver-observation.json`, `i2-diag-vite.log`, `diag-smoke.log`,
and `SHA256` (verified against the host after copy). Secret scan before commit: the alice, bob and tap
tokens, every relay.keys fragment, and private-key PEM/JWK markers. **0 hits.**
