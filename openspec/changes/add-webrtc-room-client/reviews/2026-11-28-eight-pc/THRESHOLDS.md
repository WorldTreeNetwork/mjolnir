# Eight PeerConnections at 720p

Declared before the run. A result below these lines is a fail. The script does not rewrite them.

- Platform label: `framework`. This is the requested host run.
- One Chromium process is the scored browser. It must hold 8 `RTCPeerConnection`s: one WHIP publish and seven WHEP subscribes. Seven publisher processes exist only to feed those subscribes. Eight pages with one connection each are not a pass.
- Steady window: 20 seconds, sampled once a second, after all 8 connections are `connected` and each of the 7 inbound videos has already decoded at least 30 frames.
- Every sample, every inbound video: `frameWidth` 1280 and `frameHeight` 720. One sample at any other size fails. 640-wide is not accepted.
- Across the window each inbound video gains at least 300 `framesDecoded`. `freezeCount` does not increase. One decoded frame is not a pass.
- The outbound WHIP video reports 1280×720. Harness cap is `maxBitrate` 2_000_000 bits/s, `scaleResolutionDownBy` 1, `degradationPreference` `maintain-resolution`. That cap is under the existing WHIP rail of 2_500_000. The harness does not drop the cap or the resolution if the browser negotiates lower.
- More than one outbound video encoding is recorded and fails. The cause is simulcast, not a lowered gate.
- Each of the 7 inbound audio tracks increases `totalAudioEnergy` or `bytesReceived` across the window. One track is also FFT-checked for a peak between 400 and 480 Hz.
- The 7 tile paths are exactly the 7 invited publisher paths.
- After Leave, the scored page reports 0 open PeerConnections and a DELETE for each session it committed.
- CPU and RSS of the scored Chromium and of `mjolnir-edge` are recorded every sample. They are measurements, not a second pass bar.
- Shared Brave is not launched or killed. No CI container. No product edit.
