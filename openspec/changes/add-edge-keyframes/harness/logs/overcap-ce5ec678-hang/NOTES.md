# ce5ec678 Hang+hog once, readiness stop

One authorized `RUN=1` of `793b501f` against unchanged edge `ce5ec678`. Script exit 2. The hog binary was not spawned. There is no cap line and no post-cap sample. `.13.4` stays open.

Two earlier attempts the same evening died before Chromium: Vite wrote a 0-byte log because `PATH` resolved `node` to `/home/dorje/.local/share/vite-plus/bin/node`, which does not start. `/usr/bin/node` is v26.13.0. The script now puts `/usr/bin` first, starts the cert fingerprint listener, and copies redacted logs before the trap deletes the once-dir. Those two attempts are not this result.

## Runtime

- Edge binary sha256 `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`. Not rebuilt.
- Hog binary sha256 `e51a323ca7981470d43d17a7ee541ca8c230b11ea409c125b9b76b17595ceb78`. Built from the Hang-control source and unused by this process.
- Host source sha256: `main.rs` `a647f76ed02d8e9b1552a7fe390f35a7cf1b8cf9924dc8ed84837d88deb2d059`, `hang-overcap.mjs` `41671463868219a4dc8c4a3a89f1e213e6c376dfcadc09af0d3da5bc2957c728`.
- Mint at `2026-11-29T20:53:45Z`. Three tokens, `kind=open`, room `cam`, `exp=1795986225` (600s). Caller sub is the fixed 09-repeated 32-byte id. Owner `cGfHiC6Kgg3FpFZvgwGcswsCRtp4aBP2fzuXRQPizuN`.
- Ports: admission `127.0.0.1:18486`, relay `127.0.0.1:19486`, media mux `127.0.0.1:24716`, pages `127.0.0.1:18126`, watch `127.0.0.1:18125`.
- Cert pin served: `56953acba926489cc141ff692bc684cb46356436b8d96af26e578b305e35aeba`. One `GET /certificate.sha256` returned 200.
- Deadline in the driver is 60s. The node process exited at the gate, before that deadline and before the hog.

## What was observed

`hang.out` is two lines:

```
{"step":"publish","location":"present","error":null,"connectMs":0}
{"step":"ready","ready":false,"frames":[0,71],"stamps":[null,4276997],"toneHz":[null,null]}
```

`connectMs:0` is what the page reported. The edge still logged an accept, so the WHIP session existed. The driver prints the location as `present` and does not keep the session UUID when the gate fails, so this run has no WHIP session id for a later DELETE matrix.

Edge at `20:53:47.126489Z`: `whip publish accepted broadcast=alice/cam instance=8507e25035e06bfde2acde5b9c151608 cap=2500000`. Keyframe gate `causes=["period"]` at `20:53:49.215511Z` and `causes=["join"]` at `20:53:50.216073Z`, both `sent=true`. Cap-line count 0. `hog/cam` count 0.

Relay sessions, both root `t/cGfHiC6Kgg3FpFZvgwGcswsCRtp4aBP2fzuXRQPizuN/~open/cam`:

- `94349fbc132fcf02f9f52dce8ab3518e` publish `alice/**` at `20:53:47.121750Z` (the edge).
- `4629db168b616fd65b0c3615e65eaac0` publish `watch/**` at `20:53:50.023831Z` (the Hang reader).

The gate requires both samples to carry a non-null stamp. Frames went 0 to 71 and the second stamp is `4276997`, but the first stamp is null, so `ready` is false and the hog is not started. `toneHz` is null on both samples. Audio delivery was not measured.

## Slot

Release file after cleanup: `released 2026-11-29T20:53:52Z hang-overcap`. Held marker gone. Hosts line for `mj134-hang.test` removed. Once-dir removed. Ports 18486, 19486, and 18125 were not listening afterward. Live relay UDP 443 was not used.

## Limit

This is a readiness failure of the prepared gate, not a cap result. One painted timestamp after a null first sample is not two stamped samples under `readyPair`. Post-cap progress on the same receiver was not observed. No ingress byte counter was read. A DELETE tombstone was not taken.