# Withdrawn as the control. See CONTROL.md.

The Rust WHIP/WHEP control in this crate is not the proof. `cc39a277` still exited 101 with `delivered=false seq=0` and two kept bodies `{"error":"not_started"}`. That does not accept or reject the cap. The next control is the Chromium WHIP plus pinned Hang watch from `18b78ac8`, with its own reader token. The hog stays this native sender. Do not run it until that watch shows moving decoded frames. Framework is the meter's for the datagram fault test.

# One later full run. Not started until control delivery is recorded.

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

Keep the edge log, the publisher stdout/stderr, and the `recv t_ms= seq=` lines. Redact bearers. Do not infer an overshoot from how many frames the publisher imported. The process starts the control WHIP, waits until that session id exists and the receiver has stored a sequence (at most 12 s). A WHEP body containing `"not_started"` or `"codec_unavailable"` is kept whole (`status=` and `body=`) and retried at most four times inside the deadline, because the first keyframe can land after the first 5 s catalog wait. Stop at the first 2 s of new control sequence numbers after the single cap line; the process then DELETEs the control session and checks that the sequence stops. `hog_client_finished` is printed. The pinned client may not surface the RTP close inside the deadline, so that flag is not a pass condition. That Rust receiver is not the acceptance control. The full run stays off until the Hang watch in CONTROL.md has recorded increasing decoded frames.
