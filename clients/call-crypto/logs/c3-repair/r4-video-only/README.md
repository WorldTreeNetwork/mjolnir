# R4 video-only receive (mjolnir-rurh.9.12) — receipts

Review c3-client-65797f01 R4: `Watch.Player` with audio muted still constructs Audio.Source /
Decoder / Emitter and warms the render worklet (`decoder.ts#runWorklet`: "do it even if disabled").
Fix: when the audio receive gate is closed the reader builds `page/video-player.ts`
`VideoOnlyPlayer`, a composition of the pinned PUBLIC exports (Broadcast, Video.Source, Sync,
Video.Decoder, Video.Renderer) as the pinned `@moq/watch` index documents. No upstream fork.

| receipt | what | rc |
|---|---|---|
| node.log | node --test call.test, session.test (parent R2 abb7376d intact), ports.test | 0 (168/168) |
| bun.log | same under bun | 0 (168/168) |
| tsc-root.log | strict tsc, root + call/ + page/ports(.test) | 0 |
| tsc-page.log | scripts/typecheck-page.sh: genuine page TS vs pinned Hang/DOM (adds video-player.ts) | 0 |
| pinned.log | scripts/test-watch-pinned.sh: ACTUAL pinned @moq/watch, real audio+video catalog | 0 (5/5) |
| mutant-M1 | reader always builds Watch.Player (diff exact) | 1 — killed by ports.test R4 case |
| mutant-M2 | VideoOnlyPlayer also builds muted-Player audio (Audio.Source + Decoder enabled=false) | 1 — killed by "all audio APIs present" pinned case; control still passes |

Pinned cases: all audio APIs present-and-supported, then each of AudioEncoder / AudioDecoder /
AudioWorkletNode missing → zero AudioContext / AudioWorkletNode / AudioDecoder / AudioEncoder
constructions and zero worklet loads, camera rendition selected, audio catalog observed arriving,
video decoder enabled. The control (runs first) proves the spies are live: the real muted Player
constructs an AudioContext against the same catalog. One residual trace in pinned.log is the
control Player's Audio.Emitter on the stub context (no GainNode graph); it is control-only.

Not covered here: browser/Framework playback (no grant). Paths sanitized: <scratch>, <repo>, ~.
