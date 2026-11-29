# ce5ec678 over-cap, fixture 85597088, stopped before the hog

One run. Publisher exit 101. No second run. `.13.4` stays open.

The fixture refused to start the hog. There is no cap line and no receiver sequence.

## Runtime

- Fixture source sha256 `63ad08ddfdbb9050ac94d48d14e01b78f92fbcae9b63cd041b64ae33a0cc3138`, same bytes as `85597088:openspec/changes/add-edge-keyframes/harness/overcap/src/main.rs`.
- Publisher binary sha256 `386eca1a46e02c622a4f4644d4c27dc37f1efa473f5ceadf37e1b1d89ed2648c`.
- Edge binary sha256 `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`. It was not rebuilt.
- Mint: both tokens `kind=open`, room `cam`, `exp=1795980909`. At `t_ms=0` (`unix=1795980310`) each had 599s left. Deadline 40s.
- Ports: admission `127.0.0.1:18484`, relay `https://mj134-8559.test:19484`, media `127.0.0.1:24714`.

## What was parsed

Control WHIP returned `201` at `t_ms=38` with `location=/session/d3cabe3b-cd43-40d5-b4be-3fbe838ba3bb`.

The edge accepted that leg at `19:25:10.104104Z`: `broadcast=control/cam` `instance=c6c3d2c499f098af58ea5ee2b05d400a` `cap=2500000`. There is no `hog/cam` accept.

WHEP `/whep/cam/control/cam` returned `HTTP/1.1 409 Conflict` at `t_ms=5084` and again at `t_ms=10090`. The fixture classified both bodies as `not_started` and did not keep the raw JSON. `RECEIVER` is absent. The process panicked with `no control delivery before hog (not_started)`.

The edge log has no `ingest exceeded its cap plus burst` line. The edge process was still up when the publisher exited; the driver then killed that process.
