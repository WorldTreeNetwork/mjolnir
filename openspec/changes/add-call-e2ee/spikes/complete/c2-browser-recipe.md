# C2 integration (b): product bridges in the browser — recipe (prep, not run)

Status 2026-12-02. Nothing in this file has run. Old standalone crypto/canned
page logs are not product acceptance.

## What is proven, and how

- **Proven:** the product `EncryptBridge`/`DecryptBridge` (frozen at
  `774a041e` under review) moving synthetic media through real browser
  WebCodecs and the Hang publish/watch components, over a disposable relay.
- **Media.** Synthetic sources, as the complete spike's `page.ts:39-46` did:
  `canvas.captureStream(30)` → `Publish.Video.Capture({source})`, and an
  `OscillatorNode` (440 Hz) → `MediaStreamAudioDestinationNode` →
  `Publish.Audio.Capture`. No physical camera and no fake-device flags.
- **Browser.** The shared preview browser. `preview_status` currently reports
  it unavailable; when a page is ready, run `preview_status` then
  `preview_open`. Playwright is the fallback only if the tool can't do the
  job, two attempts fail, or by user preference; quote the actual error.
- **Codec.** WebCodecs only, with no `@moq/libav` WASM. The earlier hang-watch
  harness (`openspec/changes/add-edge-keyframes/harness/hang-watch/
  vite.config.ts`) runs a Vite dev server with pinned packages aliased to
  `$PIN/js/*` source. Its `libav()` plugin acts only in production builds, so
  no Nix build is needed.

## Page (source to write; small)

- **Publisher page.** Synthetic capture goes into a LOCAL `Origin.Producer`
  through the Hang publish broadcast. The product `EncryptBridge` then
  publishes into the relay session origin. The relay and local origins are
  distinct objects; no stats/echo paths.
- **Reader page.** Room-token session → `followConnector(sessionOrigin, path)`
  → `DecryptBridge`. Its local mirror origin feeds `<moq-watch>`. The checks
  are frames painted, the audio FFT peak at 440 Hz, and `load` and events
  exported to `window`.
- **Scenarios:**
  1. join;
  2. late audio (attach the oscillator after video);
  3. 1 s refresh: a late-joining reader converges;
  4. reconnect: drop and re-create the reader session, same policy/bridge
     semantics per the contract;
  5. retire: the publisher calls `retire()` and the reader gets
     `instance_ended`, with no plaintext afterwards.
- **Positive and negative controls:**
  - a plaintext control broadcast must be visible in the relay capture, so the
    marker scan actually works;
  - the encrypted run must show no marker, semantic or manifest text
    (including the literal `bridge.tracks`, per A2);
  - a reader with a token but no credential must not render.
- **Wire introspection:** the relay keylog and pcap are limited to the
  disposable harness (A1 rules). Without a relay keylog, introspection falls
  back to the session-level TRACK_INFO/`load` evidence already used in L1.

## Inputs, exact

| Input | State | Needed |
|---|---|---|
| moq pin `4a6f522483168ace392718d68b58a402533c897d` | present (cargo git checkout); C2 sources verified by `scripts/pinned-deps.sh` (1,379 files) | — |
| Pinned JS for the page (`watch`, `publish`, `hang`, `video`, `msf`, `json`, `ui`, `signals`, `net`, `clock`, `e2ee`, `common`) | Sources present. `$PIN/js/watch` and `publish` have no `node_modules`; the hang-watch `node_modules` symlink dangles. | Third-party dependencies: `vite@8.3.6` (cached), `solid-js@1.9.18` (lock; cache has 1.9.20), `media-captions@0.0.18` (cached), `mediabunny@1.65.2` (lock; **cache has only 1.66.5**), `@kixelated/libavjs-webcodecs-polyfill@0.5.6` (cached), `zod@4.6.7` (cached), plus their transitive deps. An offline exact-lock install is not guaranteed (mediabunny and solid-js differ). Option A: a page-local install of the exact lock versions (network, about tens of MB). Option B: use the cached nearby versions and record the deviation. Either is lightweight; no blanket workspace install. |
| Disposable relay (`moq-relay` at the pin, or the spike `complete_server` test binary) | **absent.** No binary on this Mac; `$PIN/target` (1.7 GB) holds only intermediate deps. | A Rust build. **Mac disk is 15 GiB free (97% used)**, so no local heavy Rust build without your resource choice. Otherwise the Framework once a read-only reconnect confirms the old cargo/rustc are gone. |
| TLS for WebTransport to localhost | `relay.toml` `tls.generate=["localhost"]` plus `/certificate.sha256` pinning, as in the spike | — |
| Browser | shared preview (WebCodecs, H.264/VP8 encode in Chromium) | — |
| Codec | Bridge is codec-agnostic. Firefox → native emitted codec (I2) stays unresolved and is not claimed. | Coordinate with the parent after a trace. |

## Finite sequence once a relay binary exists

1. Write `page/` (publisher and reader entries, about 200 lines) importing
   `clients/call-crypto/bridge.ts` unchanged, plus a Vite config copied from
   the hang-watch harness (aliases and worklet; libav is build-only).
2. Start the relay (disposable, generated cert), then the Vite dev server.
3. `preview_status` → `preview_open` the publisher, then the reader, in a
   second tab. Run scenarios 1–5 and collect the exported `window` results.
4. Relay capture plus the marker scan, with the plaintext positive control.
5. Commit the page, the logs and the results.
