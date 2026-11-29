# .15.3.1 source choice

Seven browser publishers. The failing run was one Chromium holding 1 WHIP + 7 WHEP against seven Chromium WHIP publishers. A native publisher would change the codec and the route, so a pass or a fail would not say whether co-location caused the freezes.

`source-ready.json` is seven publishers measured one at a time. That file does not show seven senders at once. `source-combined.json` is the same pages started together. The Framework window still has to record those seven sender series during the same viewer samples.

This Mac probe is source cadence only: a painted counter, a 440 Hz oscillator, and `framesSent` on a loopback PeerConnection. It is not the Framework room path and it does not read a fixture header. The tone bin is about 23 Hz, so 431 Hz is the 440 Hz oscillator.

The Framework half is `viewer.mjs`. It keeps the same one-browser 8 PeerConnection page, 1280×720, and the no-freeze gate. It adds packetsLost, nackCount, pliCount, jitter, jitterBufferDelay, totalDecodeTime, framesDropped, roundTripTime, qualityLimitationReason, and host load plus process CPU with raw timestamps. It does not start while packaging/CI owns the slot.
