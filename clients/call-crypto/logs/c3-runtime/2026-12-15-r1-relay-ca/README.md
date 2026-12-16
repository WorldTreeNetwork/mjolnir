# C3 R1, second run: relay leaf signed by a run-local CA (2026-12-15, Framework)

Follows `../2026-12-15-r1-r3/`. Same pinned gateway (`393a22fe…dd329`), same staged page build
(`6f148e2777fde335c73b`), source `cb6317fd` clean. Overall rc=1. Not independently reviewed.

**What changed.** The relay harness is PATCHED (sha256 `b6fcba5d…d5d5`, not the accepted C2
bytes `a13cb714…`): it serves `HARNESS_TLS_CERT`/`HARNESS_TLS_KEY` instead of minting a
self-signed leaf. The run used `R1_RELAY_KIND=ca`: a second run-local CA, trusted in the
disposable profile, signs a leaf for `relay.example.test`, mapped to 127.0.0.1.

## Result

| | Relay, normal trust | Relay, fallback | Execution |
|---|---|---|---|
| Chromium 158 | fails: `QUIC_TLS_CERTIFICATE_UNKNOWN` | BYPASS connects | 32 pass, 1 fail, 6 notes (as the first run) |
| Firefox 157 | fails: `relay connect failed` | PREF connects | 22 pass, 12 fail, 7 notes |

- **Chromium does not accept a profile-trusted CA for WebTransport.** The same kind of anchor is
  accepted for the page over TCP. Normal relay trust in Chromium therefore needs a chain from a
  public CA; no local anchor reaches it.
- **Firefox accepts the CA-signed leaf only with PREF**
  (`network.http.http3.disable_when_third_party_roots_found=false`). With the self-signed leaf of
  the first run it did not connect in either mode.
- **Capture worker executes in Firefox** (host and guest): the worker posts `ready` from its
  top-level code. It reports no `MediaStreamTrackProcessor`, so no frame loop runs in it. Its
  negatives pass: 404 and wrong content type leave video unavailable with no other URL tried, and
  `worker-src 'none'` records a `worker-src` violation.
- **Firefox audio never goes live** (`audio_idle` on both sides, video live, both connected).
  `addModule(capture-worklet.js)` resolves, but no `AudioWorkletNode` is constructed, the render
  worklet is never requested, and no error or policy violation is reported. All 12 Firefox
  failures are this one condition (10 worklet checks, the capture-live check, the proxy control).
  Cause not investigated; media is synthetic (`media.navigator.streams.fake`).
- **The script-src negative reports in Firefox** (a `script-src-elem` violation event and a
  console message) and still not in Chromium (the load is refused, nothing is reported).

## Still unproven

- Normal relay trust in either browser. Needs a publicly issued chain (`R1_RELAY_KIND=public`).
- AudioWorklet execution in Firefox.
- A capture-worker frame loop in any engine.
