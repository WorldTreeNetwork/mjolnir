# Calls on a local build of the call page, 2026-12-27 (UTC)

Checks for `mjolnir-rurh.5.2` (Firefox sends video) and `mjolnir-rurh.5.3` (the page says what is
happening). Design and reasons:
[`proposal-2026-12-27-firefox-video-and-states.md`](../../../../openspec/changes/add-call-e2ee/proposal-2026-12-27-firefox-video-and-states.md).

**This is not the production page.** Production still serves build `97c932fb005241886828`, which has
none of these changes. Nothing was deployed and there was no SSH.

## Setup

| Item | Value |
|---|---|
| Page | Built on this Mac with `scripts/build-page.sh` from the sources committed with this record: build `d083838f8ada269806dc`, source digest `67a1341b09eb7c1bf2071b8e6ef730717bbf980465cce2711958ec6b06b743a1` |
| Served by | `node page/serve-built.mjs <build> --port 18130 --relays "https://media-relay.worldtree.network:443"`, opened as `http://localhost:18130/call` |
| Relay | The production relay, `https://media-relay.worldtree.network:443`. Admission from `mj relay token` |
| Mac | macOS 27.0.1 (26A434), arm64 |
| Browsers | Firefox 161.0.1 (Playwright channel `moz-firefox`), Brave 159.0.8154.113; both headless, playwright-core 1.61.1 |
| Media | Synthetic: each browser's fake camera and microphone. No real camera, no real microphone |
| Time | The two calls 01:28:34 to 01:30:56 UTC; the no-video and timing runs in the half hour after |

Relay use for this work, all of it: six two-person calls of about one minute each (four on earlier
builds of this change, not kept; the two below) and about ten sessions of one person for a few seconds.

## Result

| Check | Firefox owner, Brave guest | Brave owner, Firefox guest |
|---|---|---|
| Driver exit status | 0 | 0 |
| Both sides reach "In the call." | yes | yes |
| Guest's first line (was the raw text `guest_ready`) | "Ready. Join the call when you want to." | the same |
| **Firefox's video decoded by Brave** | **yes**: 263 to 1027 pictures in 25.7 s (29.7 per second), `avc1.42E01E` | **yes**: 184 to 870 in 25.7 s (26.7 per second), `avc1.42E01E` |
| Brave's video decoded by Firefox | yes: 112 to 620 in 25.7 s (19.7 per second), `avc1.640028` | yes: 113 to 622 (19.8 per second), `avc1.640028` |
| Audio heard both ways, and silent after mute | yes | yes |
| Camera off: what the other side is told | `peer_video_off` after 618 ms and 638 ms; the line says "No video", never "Video playing" | 442 ms and 612 ms; the same |
| Camera on again | `peer_video_playing` after 1.9 s and 1.1 s | 0.9 s and 1.4 s |
| CSP reports before the screenshot | 0 on both sides | 0 on both sides |
| CSP reports made by taking the screenshot | Firefox 1, Brave 0 | Brave 0, Firefox 1 |
| Track trouble shown (`peer_track_*`) or logged (`call: remote …`) | none occurred | none occurred |

Brave's fake camera gives about 20 pictures a second, which is why Firefox counts fewer.

What Firefox's encoder did, from the page's own console lines and the driver's record of every
`VideoEncoder` the page made:

- `avc1.640028` (High) and `avc1.4D401F` (Main): realtime gave an `EncodingError`; quality gave output
  only after a flush. Refused, reason `buffers`, because Baseline was better.
- `avc1.42E01E` (Baseline): realtime gave an `EncodingError`; quality gave output promptly. Accepted.
  The page's line: `call: H.264 realtime encoding gave no output here; sending video in quality latency
  mode (avc1.42E01E prefer-hardware 640x480: realtime=error quality=prompt)`.
- The encoder that sent the call's video was configured `avc1.42E01E 640x480 quality constant
  prefer-hardware`.

Brave's encoder was configured exactly as before the change (`avc1.640028 … realtime`), no errors.

## When no H.264 encoder works (`no-video.jsonl`)

One person joins alone; the browser's `VideoEncoder` is replaced, before the page loads, by one that
fails in a chosen way (`browser/prod-call/no-video.mjs`).

| Browser | Stub | Camera line ends at | After | Text says | Microphone |
|---|---|---|---|---|---|
| Firefox | `isConfigSupported` answers false for every H.264 config | `video_codec_unsupported` | 1.2 s | "cannot be sent from this browser" | live |
| Firefox | every H.264 encoder reports an `EncodingError` | `video_codec_unsupported` | 1.2 s | the same | live |
| Firefox | an H.264 encoder never puts out a chunk and never errors | `video_unavailable` | 10.6 s | "10 seconds"; never "cannot be sent" | live |
| Brave | every H.264 encoder reports an `EncodingError` | `video_codec_unsupported` | 0.6 s | "cannot be sent from this browser" | live |

## Encoder timing (`encode-latency.jsonl`)

`browser/prod-call/encode-latency.mjs`: no relay and no call page. 90 synthetic frames, one every
1/30 s, no flush until the end. Time is from `encode()` to the chunk with the same timestamp.

| Browser | Configuration | `isConfigSupported` | Chunks | Median | 95% | Most frames held |
|---|---|---|---|---|---|---|
| Firefox 161 | High, Main or Baseline, realtime | true | 0, `EncodingError` | | | |
| Firefox 161 | High 640x480, quality | true | 90 | 465 ms | 466 ms | 15 |
| Firefox 161 | Main 640x480, quality | true | 90 | 467 ms | 475 ms | 15 |
| Firefox 161 | High 1280x720, quality | true | 90 | 468 ms | 474 ms | 15 |
| Firefox 161 | **Baseline 640x480, quality** | true | 90 | **34 ms** | 36 ms | 2 |
| Firefox 161 | Baseline 640x480, quality, software | true | 90 | 34 ms | 40 ms | 2 |
| Firefox 161 | Baseline 1280x720, quality | true | 90 | 34 ms | 36 ms | 3 |
| Firefox 161 | Baseline 1920x1080, quality | true | 90 | 36 ms | 38 ms | 4 |
| Brave 159 | Main or Baseline 640x480, realtime | true | 90 | 10 ms | 14 to 16 ms | 2 |
| Brave 159 | High, Main or Baseline 640x480, quality | true | 90 | 6 to 9 ms | 9 to 14 ms | 2 |
| Brave 159 | High 640x480, realtime, the first encoder made in the process | true | 90 | 1592 ms | 2762 ms | 85 |

No chunk came out of order in any run. The last Brave row is the first hardware H.264 session of a
new browser process; later sessions in the same process do not show it. Brave answers
`supported: false` for Baseline level 3.0 at 1280x720 and above; that never matters there because
Brave's High profile works in realtime.

So on this Mac the cost of quality mode in Firefox is about 34 ms from frame to chunk with Baseline,
and about 465 ms with High or Main. Firefox has no realtime H.264 number to compare with: it gives no
output. Brave's realtime Baseline, 10 ms, is the nearest reference.

## The inline style Firefox reported

The 2026-12-26 Firefox runs each logged one blocked inline style (`style-src-elem`) at about +81 s.
That is the driver's screenshot, not the page:

- with the page left alone, Firefox reports none;
- each `page.screenshot()` in Firefox adds exactly one report (tried: viewport, full page, default
  options, `animations: "allow"`, `scale: "css"`, `caret: "initial"`); Brave adds none;
- the built page holds no code that makes a `<style>` element or sets a `style` attribute.

`drive.mjs` now counts CSP reports before and after each screenshot (the two rows above). The CSP is
unchanged and the page needed no fix.

## Not tested

- A real camera or microphone, a second machine, another operating system, Safari, Chrome itself.
- Any Firefox other than 161.0.1 on this Mac. Whether another Firefox refuses realtime H.264 is not known.
- Screen share in a browser.
- A real track failure. No `track_failed`, `track_refused` or `track_exhausted` happened in any call,
  so the per-person "reconnecting / waiting / nothing since a connection problem / stopped" lines and
  the `call: remote …` console line have only their unit tests (`page/peer-view.test.ts`,
  `page/ports.test.ts`).
- Calls longer than about a minute, more than two people, a poor network.
- The production page: it does not have these changes.

## Files

`2026-12-27-local-build/`: `firefox-owner.json` and `brave-owner.json` (the driver's full record,
redacted by the driver), one screenshot per side with every text box masked, `no-video.jsonl`,
`encode-latency.jsonl`. The search for token and private-key markers that the task requires before
committing evidence was run over that folder and found nothing.
