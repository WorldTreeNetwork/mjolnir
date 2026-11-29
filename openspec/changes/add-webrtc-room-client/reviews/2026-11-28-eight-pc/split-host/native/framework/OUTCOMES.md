# Native seven-source viewer window

Platform: Framework. Ingress is native MoQ (pre-encoded VP8+Opus, ffmpeg `-re` copy into `harness publish`). This is not a WHIP ingest result. The viewer is one Chromium: 1 WHIP of the existing y4m/wav fixture plus 7 WHEP. Gate unchanged: 1280×720, freezeCount must not rise.

A first attempt used an IVF remux. The importer rejected it (`invalid display aspect`) after about one second. That run is not this result. The owned edge from that attempt was killed. The file used here is `counter-pub.mkv`, encoded once.

Warmup before the viewer, six seconds, seven publishers: 180 frames each, 30.0 fps. Progress `speed` at the end of the window was 1.02x. The cumulative `frames/viewer_seconds` line in `source-during-viewer.txt` includes the warmup and is not the rate.

Viewer, 20 samples, one browser: `pcs` 8 at the first and last sample. Seven inbound video SSRCs, all 1280 wide. Frames gained across the samples: 589, 596, 582, 582, 583, 582, 551. freezeCount delta 0 on each. packetsLost 0, nackCount 0, pliCount 0. The viewer's own outbound video ended at 602 frames, 1280, `qualityLimitationReason` none. Host load stayed about 0.66 to 0.73.

The edge log also has `current group evicted; skipping to next buffered group` on `0.mkv-v`. Decoded fps stayed near 30 and freezeCount did not rise. That warning is part of the raw log, not a hidden pass.

Owned relay, edge, and page processes were killed after the window. Shared Brave was not touched. Slot released.
