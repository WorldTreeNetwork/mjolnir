# Control delivery first. Hog stays off.

`CONTROL_ONLY` defaults on. The process returns after the control receiver's sequence counter moves. It starts the hog only when `CONTROL_ONLY=0`, and only after that counter has moved.

`Client::publish` offers whatever the local catalog lists. The edge does not copy that catalog. Ingest creates a VP8 rendition when a keyframe arrives (`DeferredVideo::decode`). `whep::resolve` waits 5 s for the remote catalog and the edge answers `{"error":"not_started"}`. The control publisher therefore decodes the 10-byte 320×240 keyframe from the vendor test before it dials, and repeats it once a second. That is 80 bit/s of video plus the 80 kbit/s Opus control track, under the 2.5 Mbit/s cap. Non-2xx responses keep `status=` and `body=` (a body containing `eyJ` is `[redacted]`).

# One later full run. Not started until control delivery is recorded.

Do not start this until the parent grants the Framework slot. The edge binary stays `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`. Build only this crate, with `CARGO_BUILD_JOBS=1` and `CARGO_TARGET_DIR` outside the release target.

Mint two real `Mint.issue` tokens, room `cam`, participants `hog` and `control`, `kind=open`, ttl 600. At admission both must have at least 180 s left. Pass the unix expiries as `HOG_EXP` and `CONTROL_EXP`. The process prints those against `t_ms=0` and exits if the 40 s deadline is not well before either expiry.

```
EDGE_BIN=/tmp/mj132-target/release/mjolnir-edge \
EDGE=http://127.0.0.1:18481 \
ROOT=<open root, no token> \
EDGE_LOG=/tmp/mj134-overcap/edge.log \
EDGE_PID=/tmp/mj134-overcap/edge.pid \
HOG_TOKEN_FILE=/tmp/mj134-overcap/hog.tok \
CONTROL_TOKEN_FILE=/tmp/mj134-overcap/control.tok \
HOG_EXP=<unix> CONTROL_EXP=<unix> DEADLINE_SECS=40 \
/tmp/mj134-overcap-target/release/overcap-publisher
```

Keep the edge log, the publisher stdout/stderr, and the `recv t_ms= seq=` lines. Redact bearers. Do not infer an overshoot from how many frames the publisher imported. The process starts the control WHIP, waits until that session id exists and the receiver has stored a sequence (at most 12 s). A WHEP body containing `"not_started"` or `"codec_unavailable"` is kept whole (`status=` and `body=`) and retried at most four times inside the deadline, because the first keyframe can land after the first 5 s catalog wait. Stop at the first 2 s of new control sequence numbers after the single cap line; the process then DELETEs the control session and checks that the sequence stops. `hog_client_finished` is printed. The pinned client may not surface the RTP close inside the deadline, so that flag is not a pass condition. That full run stays off until a control-only run has recorded `delivered=true` and a moving `seq`.
