# .13.1 Hang watch against WHIP

Plaintext open playback. The page is pinned `@moq/watch` 0.6.2 (`<moq-watch>`), not a raw reader and not WHEP. This is not an encrypted-session acceptance.

## Stack

- Pin `4a6f522483168ace392718d68b58a402533c897d`. rustc 1.96.0 (`ac68faa20` 2026-05-25). bun 1.3.14.
- Vite dev server `127.0.0.1:18125` loads the pin `worklet()` plugin and the pin `libav()` plugin. `libav()` applies only to production builds. `@moq/libav@0.1.0` is not on npm and `js/libav/build.ts` needs Nix, which is not on PATH, so no wasm was emitted. Playback used Chromium WebCodecs.
- Gateway is the accepted harness: `harness relay` (in-process `moq-relay`, `web.ws = false`) plus `edge` with `EDGE_INGEST_MBPS=2.5`. Publisher is `pages/rtc.js` WHIP in Brave, fake-capturing `testsrc2` 1280×720 and a 440 Hz wav. Tokens come from `harness mint`. The signed root is `t/<owner>/cam`, publish `alice/**`, subscribe `**`. The player name is `alice/cam`.
- The relay is UDP on `127.0.0.1`. A TCP listener on that same port serves `/certificate.sha256` (64 hex chars). The watch URL is `http://127.0.0.1:<port>/?jwt=…` so `@moq/net` pins the hash and dials WebTransport. `localhost` resolved to IPv6 and the dial was refused. The harness cert is valid 2026-11-20 through 2026-12-03 and lists `127.0.0.1`, because a WebTransport hash pin rejects a cert that lives longer than 14 days. That cert change is the spike harness only.
- Browser path: Playwright 1.49 driving Brave (`executablePath`). There is no Chrome.app, and the preview browser cannot pass `--use-file-for-fake-video-capture`. The watch page opens after WHIP `connectMs` returns.

## Result

ALPN `moq-lite-06`. Each late join subscribed `catalog.json`, `1.opus`, and the video track, then painted a decoded canvas. Two samples show the media timestamp advancing and the left and right halves of testsrc2 (green against magenta). An `AnalyserNode` on `audio.out.root` peaks at 439.45 Hz (fft bin of a 440 Hz tone at 48 kHz / 8192). `audio.out.stats.frameCount` stayed 0; the tone is the playback evidence.

| codec | late-join video frames | tone | catalog before the 640×360 constraint | catalog after |
| --- | --- | --- | --- | --- |
| VP8 | 18 → 143, then 233 | 439.45 Hz | `0.vp8` | `0.vp8` |
| H264 | 26 → 112, then 202 | 439.45 Hz | `0.avc3` | `0.avc3/1` |
| VP9 | 103 → 148, then 238 | 439.45 Hz | `0.vp9` | `0.vp9/1` |
| AV1 | 33 → 142, then 232 | 439.45 Hz | `0.av1` | `0.av1/1` |

VP8 kept one track. H.264, VP9, and AV1 minted a new rendition when the publisher track was constrained to 640×360, and the element followed it (`subscribe close` on the old name, `subscribe ok` on the new). VP9's two late-join pictures stayed inside an 8-level pixel delta while `frameCount` and the painted timestamp still moved (26 ms → 4756 ms); the resolution step then painted 640×360.

Logs, tokens redacted: `logs/hang-watch-13.1-vp8-h264.log`, `logs/hang-watch-13.1-vp9-av1.log`.

No player defect was filed. `.13.1` stays open for the parent.
