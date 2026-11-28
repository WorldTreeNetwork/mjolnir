# Eight PeerConnections at 720p — Framework run

Not a pass. The resolution gate held. Three of the seven inbound videos increased `freezeCount` during the 20 second window. The threshold was not lowered.

## Slot

Framework load was 0.68 when the run started. This run used Chromium 156.0.8078.79, not Brave. No CI container. After the driver exited, relay pid 3352368 was already gone and edge pid 3352369 was killed. Ports 18471, 19471, and 18171 were closed. Load was 4.62 while the machine settled, down from 8.28 at the end of the eight Chromium processes. The slot is released.

## What was scored

One viewer Chromium. `window.__pcs` length 8, all `connected`, for every sample. Tiles were exactly `p1/cam` through `p7/cam`, each caption `Playing.` at 1280×720. Seven other Chromium processes published one WHIP each so those seven subscribes had a source. They are not the scored browser. This is not eight tabs with one PeerConnection each.

Harness input, not a product change: `getUserMedia` exact 1280×720 at 30 fps, and one outbound encoding with `maxBitrate` 2_000_000, `scaleResolutionDownBy` 1, `degradationPreference` `maintain-resolution`. `__cap.encodings` was 1. No simulcast.

## Window

Twenty samples, about one second apart, after each inbound video had already decoded at least 30 frames. Every inbound and the outbound video sample was 1280×720. `qualityLimitationReason` on the outbound video stayed `none`. Outbound `framesSent` went from 38 to 384. Outbound `bytesSent` went from 33941 to 276918. That is a low bitrate because the fixture compresses; the frame size stayed 720p.

Frames decoded over the window, matched by the increasing counter rather than by stats-array index:

| Series end frames | Gain | freezeCount |
|---|---|---|
| 460 | 410 | stayed 0 |
| 416 | 381 | stayed 0 |
| 416 | 381 | stayed 0 |
| 454 | 419 | stayed 1 (already 1 before the window) |
| 405 | 367 | 0 then 1 on the last sample |
| 389 | 356 | 1 then 2 |
| 377 | 336 | 2 then 4 |

The last three gained a freeze during the window. That fails the no-freeze line. The driver's index pairing also printed `freeze 2/5/6`; those indexes are not stable across samples. The table above is the reading of `summary.json`.

Each inbound audio `totalAudioEnergy` rose (about 0.0004 to about 0.004). No FFT peak was captured, so this run does not claim 440 Hz.

Leave reported `pcs` 0 and eight HTTP 204 deletes. `incumbent` was null.

## Host

Edge pid 3352369 during the window: about 4.4% to 6.4% of one core, RSS about 75 MB to 86 MB. Relay and edge hashes are in `identities.txt`. Served page hashes are in `page-hashes.txt`. Source y4m header `W1280 H720 F30:1`. Wav is mono, 48000 Hz, 960000 frames. Gateway git on the host was `b3be2ae02c483cd2af07125de3f5b38378426de4`; the served `room.js` and `boot.js` were copied from this checkout and hashed, not taken from that host tree.

Raw samples: `summary.json`.
