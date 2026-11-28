# Ingest keyframe cost

Method. One Chromium publisher (156.0.8078.79) sends a looping fake capture into the patched WHIP ingest, through the in-process relay, and a MoQ subscriber counts video payload bytes. The three runs differ only by `KEYFRAME_POLICY`: off (the pin), trial (floor 1 s, period 2 s, loss and join on), and saturated (`keyframes.saturate`, floor 1 s). The subscriber is not a viewer PLI source.

Fixture. Generated, not a recording: ffmpeg `testsrc2=size=1280x720:rate=30`, drawtext of the frame number, 240 frames, yuv420p, plus an 8 s 440 Hz sine. The browser is capped at 2.5 Mbit/s (`maxBitrate` and `EDGE_INGEST_MBPS=2.5`) with `degradationPreference=maintain-resolution`.

Counting. `harness raw` prints each video frame's payload size and MoQ group index. A keyframe byte is the first frame of a group. Bitrate is video payload bytes over the subscriber's wall span, about 8 s, starting once frames are flowing. Audio is not included. The 2026-11-28 PSNR run's `f.live` had no `raw-frame` lines, so it does not replace this table.

| run | groups | keyframe byte share | bitrate |
| --- | ---: | ---: | ---: |
| off | 1 | 0.006127 | 1536.652 kbps |
| trial (period 2 s) | 4 | 0.041080 | 1578.314 kbps |
| saturated (floor 1 s) | 8 | 0.109786 | 1638.140 kbps |

The counted lines are `harness/logs/trace/f-*-share.txt` and `f-*-groups.txt`. Gate lines are `f-*-gate.log`.

A later capture, same fixture and cap, was rescored with unique source indexes in `harness/logs/quality-2026-11-28.md`. Coverage is unique accepted source indexes over 240 decoded source frames: off 228/240, trial 235/240, saturated 235/240. PSNR averages on those unique pairs: off 37.956573, trial 38.249578, saturated 38.201497. SSIM All: 0.982308, 0.983651, 0.984397. Duplicate source indexes dropped: 3, 3, and 5. Ambiguous: 0. Saturated decoded to 240 full frames (remainder 0); `ffprobe -count_frames` 239 was a read count. One capture each. These three averages are not a ranking and not a claim of a policy effect. Bitrate above is not from that capture. The first scorer's higher averages counted duplicate source indexes and are labeled in that log.

Against off, trial costs +41.662 kbps and +0.034953 share. Saturated costs +101.488 kbps and +0.103659 share. Saturated is the named floor hook. Its log line still carries the period cause bit; the 1 s cadence, against trial's 2 s cadence and off's silence, is what identifies it.

Reproduce from a checkout that already has the harness binaries built with `CARGO_TARGET_DIR` set, debug info off, and incremental off:

```
LAN=<host-ipv4> BIN=<target>/debug EDGE_INGEST_MBPS=2.5 KEYFRAME_POLICY=off \
  openspec/changes/add-edge-keyframes/harness/adopt-whip.sh F
```

Repeat with `KEYFRAME_POLICY=trial` and `KEYFRAME_POLICY=saturated`. The script prints `share=` and `quality_difference=missing`.
