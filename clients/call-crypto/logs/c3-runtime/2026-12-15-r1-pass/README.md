# C3 R1, fourth run: rc=0 in both browsers (2026-12-15, Framework)

Follows `../2026-12-15-r1-relay-public/`. Pinned gateway `393a22fe…dd329`, staged page build
`6f148e2777fde335c73b`, source `f043050c` clean, `R1_RELAY_KIND=public`, `R1_AUDIO=null-sink`.
Not independently reviewed. The rerun command is in `../2026-12-15-r1-relay-public/README.md`.

| | Page trust | Relay trust | Result |
|---|---|---|---|
| Chromium 158 | normal (run-local CA) | normal (public chain, no flag) | 34 pass, 0 fail, 7 notes |
| Firefox 157 | normal (run-local CA) | normal (public chain, no pref) | 36 pass, 0 fail, 6 notes |

## What changed since the third run

- **Audio output.** Firefox keeps every `AudioContext` suspended when it reaches no audio server,
  and the page builds its `AudioWorkletNode` only once the context runs. The isolated run had no
  audio server, so Firefox audio stayed `audio_idle`. The run now starts a private PipeWire
  inside its tree with hardware monitors disabled and one null sink. This was a property of the
  test environment; no page byte changed.
- **Narrowed script-src case.** It now tests the refusal: `addModule` rejects and the proxy
  receives no request for the module. Whether the engine reports it is recorded as an observation.
- **Chromium engine-side CSP check.** Chromium reports a refused worklet module nowhere (no
  `securitypolicyviolation` event, no console message, no CDP Audits issue). A CDP Audits check
  was added to the positive pass, but by that observation it cannot see a refused worklet
  either. In Chromium the evidence that the served policy admits the worklets is that they
  execute, not the absence of a report.

## Proven by this run

- Both AudioWorklets execute in Chromium and in Firefox, host and guest, under the served policy.
- The capture worker's top-level code executes in Firefox; its 404, wrong-type and
  `worker-src 'none'` cases fail closed.
- Broken or policy-refused worklet modules fail closed in both browsers, with no fallback URL.

## Not proven

- **A capture-worker frame loop in any engine.** Chromium never constructs the worker (it uses
  `MediaStreamTrackProcessor` on the main thread). Firefox constructs it, but it reports no
  `MediaStreamTrackProcessor`, so it runs no frames. The worker's Chromium negatives are therefore
  not exercised.
- Firefox has no engine-side corroboration; its evidence is realm hooks plus the uninstrumented
  pass.
- Media is synthetic. The relay harness is the patched one (`b6fcba5d…`), not the accepted C2
  bytes. The gateway is the pinned tree, not the one on `main`.
