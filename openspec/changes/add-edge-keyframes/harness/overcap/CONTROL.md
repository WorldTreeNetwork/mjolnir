# Control is the proven Hang playback. The custom WHEP reader is not.

No product edit. No Framework run. The meter has the slot for the datagram fault test.

## What failed, and what that does not decide

| run | control | result |
| --- | --- | --- |
| `2e2a729e` | native publisher, WHEP started too early | exit 101, no receiver sequence |
| `85597088` | local VP8 catalog hint, no video RTP | WHIP 201, WHEP 409 classified `not_started`, body dropped, no hog |
| `cc39a277` | 10-byte VP8 keyframe plus Opus, same token for WHIP and WHEP | WHIP 201, accept `control/cam` `cap=2500000`, WHEP 409 at `t_ms=5081` and `t_ms=10086` with body `{"error":"not_started"}`, `seq=0`, exit 101, no cap line |

Those runs do not accept a cap close, and they do not reject one. The custom reader never stored a delivered frame. Iterating that reader is stopped.

`18b78ac8` did play. Chromium WHIP of `testsrc2` 1280×720 plus a 440 Hz wav, through the product edge and `Mint.issue` `kind=open`, then the pinned `<moq-watch>` page. VP8 decoded frames moved 27 → 74 → 164. The tone peak was 439.453125 Hz. `moved` was true. Release-pair note `3b954d74` is the unchanged edge this hog still has to run against (`ce5ec678`), not a second playback.

## Separate reader

The edge pool is one relay connection per exact token (`edge.rs` holds keyed by token). `MoqConfig::dial` attaches that connection's publish origin and subscribe origin together. Pinned `moq-net` `Client::origins` then does `publish.excluding(peer_node)`. `origin::Consumer::excluding` hides routes whose hop chain contains that peer, or whose announcing session is that peer, so the peer is not served its own data. The same split is `ietf::publisher`: a subscription is not handed data that already flowed through the subscriber.

The custom fixture sends WHIP and WHEP through that one pool entry. The Hang watch does not. `watch.mjs` publishes with the page token through the edge, and the watch page dials the relay itself (`/?jwt=`). That is a second session. This note does not say the exclusion caused the 409. It is why the next reader is not the same pooled connection. Mint a second participant (the watch) with its own token. The publisher token stays on the Chromium WHIP only.

## Pieces, not a new binary

1. Publisher: `hang-watch/run-product.sh` plus `watch.mjs` `publish("VP8")`. Fake capture `alice.y4m` / `alice.wav` (testsrc2 and 440 Hz). Broadcast `alice/cam` or the same room path the hog will not use. Stay under the cap; this source is a camera and a tone, not the 1000-byte 2 ms hog.
2. Reader: a second `Mint.issue` token, participant distinct from the publisher and from `hog`. Pinned watch URL uses that token. Before the hog starts, two samples must show `videoFrames` increasing and a picture timestamp or frame time moving, plus the 440 Hz bin. An encoded `OC` sequence is not the delivery counter.
3. Hog: only `overcap-publisher`, and only after those samples. One deadline. One cap line (`ingest exceeded its cap plus burst`). After that line, the same watch samples must still advance. The hog is the session that is gone: DELETE of its id with the hog token is 204, with the control token is 403, while the control session still answers 204 to the publisher token. A 204 tombstone alone is not that distinction.

Do not rebuild `ce5ec678`. The runnable command, after the slot file is gone:

```
RUN=1 bash openspec/changes/add-edge-keyframes/harness/overcap/run-hang-overcap.sh
```

It exits 3 while `/tmp/mj132-slot-held` exists. Local checks that do not need the host: `node --test openspec/changes/add-edge-keyframes/harness/hang-watch/gate.test.mjs` and `cargo test --manifest-path openspec/changes/add-edge-keyframes/harness/overcap/Cargo.toml --offline`. The cap line does not name a broadcast. A DELETE 204 matches a live session or a tombstone, so the run also requires the same watch's decoded frame count to increase after that single line, and the two session ids to answer 204 only to their own token. Hog payload bytes are not counted.
