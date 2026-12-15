# C3 runtime packet: R3 and R1 runs, 2026-12-15

Runs of `proposal-2026-12-07-c3-runtime-packet.md` §3 (R1) and §4 (R3) on the Framework laptop
(Arch, kernel 7.3.6), at source `d53c8616` with a clean tree. Paths are sanitized to `<repo>`,
`<tmp>`, `<home>`. Every log ends in its raw `rc=`.

**Not independently reviewed.** The R1 hold test, run script and driver were written and run in
the same session. The packet asks for a review of the hold entry point before R1 counts. Read
these results as a first run, not an acceptance.

## What was consumed

| item | value |
|---|---|
| gateway binary | sha256 `393a22fe…dd329`, built from rev `b2916b50`, tree `d14eac00…` (`gateway-build-receipt.txt`). **Not the gateway on `main`**, whose tree is now `03a379bd…` |
| page | build `6f148e2777fde335c73b`, provenance `322beef2…8474`, tar `c28b39ab…`. Re-produced on the Mac from rev `16983248` with pinned bun and node, byte-identical to the f4-refresh receipts; staged with `artifact.py stage --expect-provenance-sha256`; `check-page --require` OK |
| relay | C2 harness sha256 `a13cb714…c9d15`, a fresh self-signed leaf per run |
| browsers | system Chromium 158.0.8127.107; Playwright 1.64.1 with firefox-1555 (157.0); node v26.14.0 |

## R3: real gateway TLS → Bandit — 6 passed, rc=0

`r3-run.log`. The first runs failed 0/6 for two harness reasons, fixed in `3be4cc13`:

- The run certificate lasted one day. The gateway refuses every handshake (alert
  `access_denied`) within `tls_expiry_fail_secs` (86400) of expiry. It now lasts seven days.
- Erlang `:ssl` rejects a lone self-signed peer even as its own `cacertfile`. A private CA now
  signs the leaf.

## R1: browser execution — rc=1

`r1-run.log`, `r1-chromium.json`, `r1-firefox.json`, `r1-hold.log`, `r1-receipt.txt`.

The page was served by the held R3 stack: gateway TLS listener → unix socket → `CallIngress`,
staged page, the relay's origin as the only policy relay. Browsers ran as the normal user inside
the loopback-only namespace.

### Trust, two separate fields

| | page | relay |
|---|---|---|
| Chromium 158 | **normal**: private CA in the disposable NSS database | normal **failed** (`QUIC_TLS_CERTIFICATE_UNKNOWN`); connected with **BYPASS** (SPKI flag + developer mode, relay key only) |
| Firefox 157 | **normal** | normal **failed**; **PREF** (`http3.disable_when_third_party_roots_found=false`) **failed**. No bypass exists |

This answers the packet's two live questions for this setup. Chromium does not accept a locally
trusted self-signed leaf for WebTransport. Firefox does not connect to it with or without the
pref; the page console gives no reason beyond `relay connect failed`. Neither result says
anything about a relay with a publicly trusted certificate.

### Chromium: 32 pass, 1 fail, 6 notes

Execution, per party (host and guest), from hooks installed before any page script:

- `addModule` resolved for `capture-worklet.js` and `render-worklet.js`.
- `AudioWorkletNode("capture")` and `("render")` constructed, so `registerProcessor` ran.
- Both processors posted from `process()` (405 to 615 capture messages, 76 to 80 render messages).
- The engine's own report (CDP `WebAudio`) shows two `AudioWorklet` nodes per party.
- Zero CSP violations; no CSP message on any console; every HTTP request went to the call origin.
- The uninstrumented second pass shows the same DOM contract (both connected, `video_live`
  `avc1.640028`, `audio_live`, frames advancing both ways).

Negatives, through a test-only TLS proxy in front of the gateway (its unaltered control passes):

- `capture-worklet.js` and `render-worklet.js`, each as 404 and as `text/plain`: `addModule`
  rejects, no node is constructed, no other URL is tried. 4 of 4.

Not exercised, and the one failure:

- **The capture worker never runs in Chromium.** This engine has `MediaStreamTrackProcessor` on
  the main thread, so the page never constructs the worker. Its three negatives are therefore
  not exercised. Worker execution under the served policy is still unproven.
- **Failed check:** with `script-src` narrowed to exclude the worklet files, `addModule` rejects,
  but no violation event reached the page and nothing appeared on the console. The block worked;
  the report was not observed. This check is an addition to the packet's matrix.

### Firefox: 1 pass, 1 fail

The page loads under normal trust. The relay never connects, so no execution check ran. The
packet defines this as a recorded failure.

## Deviations from the packet

- Negatives use a proxy started by the driver, not a server copy. Playwright cannot see or
  intercept AudioWorklet module requests, so browser-side interception never fires.
- The page anchor is a private CA, not a leaf, because of the `:ssl` behavior above. The relay
  anchor is still the harness's own leaf.
- Firefox prefs beyond the packet: `network.dns.disableIPv6` (Firefox may resolve `localhost` to
  `::1`; the relay binds `127.0.0.1`) and the two `network.webtransport.*` enable prefs. None
  changes trust.

## Still open

- Worker execution, and all of Firefox: both need a disposable relay that a browser trusts
  without a flag, for example a harness that accepts a CA-issued leaf.
- Independent review of the R1 hold test, script and driver.
- R3 and R1 against the gateway now on `main`.
- R2 was not re-run in this session.

## Reproduce

```bash
sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" HEX_HOME="$HOME/.hex" \
  scripts/c3/r3-gateway-bandit.sh run <out>
sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" HEX_HOME="$HOME/.hex" R1_NODE=/usr/bin/node \
  R1_STAGE=<staged page> R1_HARNESS=<harness> R1_PW=<playwright dir> \
  scripts/c3/r1-browser-exec.sh run <out>
```

`MIX_HOME` must be outside `/tmp`: the namespace mounts an empty tmpfs there. On a Mac,
`produce-artifact.sh` needs `TMPDIR` set to a path with no symlink in it, or the build refuses
its worklet modules as "hosted loader not pinned".
