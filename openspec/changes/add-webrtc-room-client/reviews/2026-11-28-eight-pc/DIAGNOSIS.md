# Diagnosis of the 11fcadd1 eight-PC capture

The no-freeze gate stays. This file does not rerun the test. Framework is on packaging and CI. The capture cannot name packet loss, jitter, decode time, NACK, PLI, RTT, GPU, or a keyframe period, because those fields were not recorded.

## What the samples show

`summary.json` has 20 samples from `t=23` ms to `t=19476` ms. Each sample has one outbound video, one outbound audio, seven inbound videos, and seven inbound audios. Every video `frameWidth` is 1280 and `frameHeight` is 720. `__cap.encodings` is 1. Outbound `qualityLimitationReason` is `none` on every sample.

Outbound video `framesSent` goes from 38 to 384 in 19.453 seconds. That is 17.8 fps and 99.9 kbit/s (`bytesSent` 33941 to 276918). The fixture header says `F30:1`. The sender the viewer itself captured was not running at 30 fps, and Chromium did not report a CPU or bandwidth quality limit.

Inbound videos, matched so `framesDecoded` and `freezeCount` never go backward:

| fps | frames gained | freezeCount | when it changed |
|---|---|---|---|
| 21.1 | 410 | 0 to 0 | |
| 21.5 | 419 | 1 to 1 | already 1 before the window |
| 19.6 | 381 | 0 to 0 | |
| 19.6 | 381 | 0 to 0 | |
| 18.9 | 367 | 0 to 1 | `t=18451` ms, at 383 frames |
| 18.3 | 356 | 1 to 2 | first interval, `t=23` ms, at 33 frames |
| 17.3 | 336 | 2 to 4 | `t=5143` ms at 124 frames, then `t=9258` ms at 166 frames |

Fourteen of 133 one-second intervals delivered fewer than 12 frames. The smallest gap on a stream is 7 frames. Streams kept decoding between freeze steps. Two of the freeze increases are inside the window, not only at the start. One is on the first interval, and two streams entered the window already at freezeCount 1 and 2. Warmup does not explain the steps at 5.1 s, 9.3 s, and 18.5 s.

Audio `totalAudioEnergy` rose on all seven inbound tracks, from about 0.0004 to about 0.004. No FFT was stored, so the tone frequency is not known. The wav is a file, not a live marker.

## What that rules out, and what it does not

The edge process in `resources.txt` stays near 6% of one core and under 90 MB RSS. Load was 0.68 at start and 8.28 when the run ended. Eight Chromium processes on that machine are enough to produce a load of 8. The edge percentage is not evidence the host was free.

The viewer's own outbound capture was already about 18 fps with `qualityLimitationReason` none. A decoder-only bottleneck on the seven inbound videos would not by itself slow the viewer's outbound `framesSent`. The inbound rates sit in the same 17 to 22 fps band. That points at the shared machine not feeding frames at the fixture's 30 fps, across both the seven publisher Chromiums and the viewer's own fake camera. It does not prove the relay dropped packets. `packetsLost`, `nackCount`, `pliCount`, `jitter`, `jitterBufferDelay`, `totalDecodeTime`, `framesDropped`, and `roundTripTime` are absent. Keyframe spacing is absent. GPU time is absent. Publisher-side `framesSent` for the seven generators is absent, so their cadence is inferred from what the viewer decoded.

This is not yet a product defect. It is a co-located generator and viewer on a host whose load reached 8.28, with a file fixture that does not prove source fps. No product change follows from this file.

## Next experiment

One discriminating run, not a longer copy of this one. Keep the same viewer page: one browser, eight PeerConnections, 1280×720, 20 seconds, freezeCount must not rise. Move the seven publishers off the viewer machine. A Mac-side synthetic publisher is enough if it burns a frame number into the picture and sends a known tone, and if its own `framesSent` stays near 30 for the window. The Framework viewer, when that slot is free, is the same eight-PC page. Record, per inbound and outbound video: `framesDecoded` or `framesSent`, `freezeCount`, `framesDropped`, `packetsLost`, `nackCount`, `pliCount`, `jitter`, `jitterBufferDelay`, `totalDecodeTime`, `roundTripTime`, `qualityLimitationReason`, and the sender's frame cadence. Record loadavg and per-process CPU on both hosts. If the remote source holds 30 fps and the viewer still gains freezes, the viewer or the path is the cause. If the source itself is not 30 fps, the generator is the cause. A longer run is justified only after a 20 second window shows a stable source and a remaining freeze.
