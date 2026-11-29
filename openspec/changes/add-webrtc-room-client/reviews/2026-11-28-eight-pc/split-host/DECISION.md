# .15.3.1 source choice

Orchestrator decision after `ebf28aaf`: seven browser encoders at once hold about 15 fps on this Mac, with host load 16.9. That refutes the browser as the load generator on either host. The viewer-isolation source is now paced native MoQ VP8, not seven Chrome encoders.

The page under test stays one browser, one WHIP and seven WHEP, 1280×720, freezeCount must not rise. The accepted relay and gateway stay as they are. Each native publisher uses its own token and broadcast path. The media is one pre-encoded moving 1280×720 VP8 file with a burned frame counter and one Opus 440 Hz file, looped and released on the IVF timestamps. Nothing re-encodes per stream.

This ingress is native. A pass does not prove WHIP ingest or browser-encoder capacity. WHIP remains a separate, already accepted path. The native route can answer the viewer and decode gate only where egress is the same WHEP path. It does not answer seven-WHIP production capacity.

`source-ready.json` is sequential browser publishers. `source-combined.json` is seven browser encoders at once. Neither is the source for the next Framework window. `viewer.mjs` still refuses to start unless `FRAMEWORK_SLOT=released`.

`source-ready.json` is seven publishers measured one at a time. That file does not show seven senders at once. `source-combined.json` is the same pages started together. The Framework window still has to record those seven sender series during the same viewer samples.

This Mac probe is source cadence only: a painted counter, a 440 Hz oscillator, and `framesSent` on a loopback PeerConnection. It is not the Framework room path and it does not read a fixture header. The tone bin is about 23 Hz, so 431 Hz is the 440 Hz oscillator.

The Framework half is `viewer.mjs`. It keeps the same one-browser 8 PeerConnection page, 1280×720, and the no-freeze gate. It adds packetsLost, nackCount, pliCount, jitter, jitterBufferDelay, totalDecodeTime, framesDropped, roundTripTime, qualityLimitationReason, and host load plus process CPU with raw timestamps. It does not start while packaging/CI owns the slot.
