# ce5ec678 control-only, no hog

One readiness check. Publisher exit 101. `.13.4` stays open. The hog was not started.

`CONTROL_ONLY` was left unset, so it defaulted on. The control publisher decoded the vendor 10-byte 320×240 VP8 keyframe before `Client::publish` and repeated it once a second. That is a local frame on track `0.vp8`. It is not proof the edge copied a catalog through WHIP.

## Runtime

- Fixture source sha256 `03fdfa891de2b50e105be916f946ef58d5780fbffa4b45c643126d42e34c9986`.
- Publisher binary sha256 `2e7e1114f046a7f461c0d1ebee5feb47e9830a5c3a260bf8a5112238b6f7eb3b`.
- Edge binary sha256 `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`. It was not rebuilt.
- Mint: both tokens `kind=open`, room `cam`, `exp=1795983156`. At `t_ms=0` (`unix=1795982556`) each had 600s left. Deadline 25s.
- Ports: admission `127.0.0.1:18485`, relay `https://mj134-ctrl.test:19485`, media `127.0.0.1:24715`.

## What was parsed

Control WHIP returned `201` at `t_ms=38` with `location=/session/e5f7d4b8-19c1-46b6-9cae-8c7e5267c368`.

The edge accepted that leg at `20:02:36.370029Z`: `broadcast=control/cam` `instance=6d043980783a0d87d5b2b79bea1c2595` `cap=2500000`. There is no `hog/cam` accept and no `ingest exceeded its cap plus burst` line.

WHEP `/whep/cam/control/cam` returned `HTTP/1.1 409 Conflict` at `t_ms=5081` and again at `t_ms=10086`. Both bodies were kept: `{"error":"not_started"}`. `RECEIVER` is empty. The summary line is `control_only=true control_session=true delivered=false seq=0`. The process panicked with `no control delivery` and that same body.

At shutdown the publisher dropped local tracks `1.opus`, `0.vp8`, and `catalog.json` without `finish()`. The edge log at `20:02:43.759209Z` has one `catalog::interval` warning (a group longer than the 1s join interval). That warning is not a subscriber sequence.

## Scope

The simpler path was the existing WHEP receiver plus a real keyframe under the cap, not a new MoQ subscriber and not a new product binary. Over-cap validation is still ingress isolation. It was not started. A later hog run waits on a control-only log whose `seq` advances.
