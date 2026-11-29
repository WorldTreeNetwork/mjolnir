# .13.1 product edge, VP8 and H.264

The earlier Hang proof (`ed203461`) played through the harness edge and a harness mint whose root was `t/<owner>/cam`. This run uses the product `mjolnir-edge` and `mjolnir-relay` binaries, and `Mjolnir.Relay.Mint.issue` with `kind=open`.

No product source change. `git diff ed2034616160a0eea27bcc8bcb9e878f70e92ce9 HEAD -- native/mjolnir_relay lib/mjolnir/relay` is empty. Mac HEAD at the write-up is `a50279de56fe926870b9844119b2b1feae0db4e9`. The binaries were built on Framework from a detached worktree at `ed2034616160a0eea27bcc8bcb9e878f70e92ce9` (`CARGO_BUILD_JOBS=1`, `CARGO_TARGET_DIR=/tmp/mj131-target`, `cargo build --offline -p` the relay package). They were not rebuilt for this note.

| binary | sha256 |
| --- | --- |
| `/tmp/mj131-target/debug/mjolnir-edge` | `10e63295b99988287710f58fd3c3071e4a28ef85fe3d132347d57e3876ad091b` |
| `/tmp/mj131-target/debug/mjolnir-relay` | `7d892889a5c320d84aee40f9c2ede5918154729b7f0a4e4938f44d511c383b28` |

Toolchain on that host: `rustc 1.95.0 (59807616e 2026-04-14)`. Browser is `/usr/bin/chromium` via Playwright `executablePath`, headless, labeled `chromium` in the sample JSON. WebCodecs played the media. Libav was not built.

## Mint

`mix run --no-start` of `Mint.issue` on the worktree. Caller `%{kind: :user, scopes: "relay:join", sub: 09*32}`, body `%{"kind" => "open", "ttl" => 600}`, participant `alice`, room `cam`.

Two different ownership checks, both as observed after the run:

| path | uid | mode | check |
| --- | --- | --- | --- |
| `/tmp/mj131-product/mint/current.jwk` | 1000 (`dorje`) | `0600` | `Mint.issue` `opts.uid` must equal the private-key owner |
| `/tmp/mj131-product/keys` | 0 | `0755` | `key_file_trusted`: directory owned by root, not group/other writable |
| `/tmp/mj131-product/keys/relay-keys.json` | 0 | `0644` | same check on the public verify set |

`uid` 1000 is only the private-key check. The public set is root-owned. Mode `0644` is world-readable and not group-writable, which is what that check allows.

Last run, 2026-11-29T05:44:38Z:

- root `t/cGfHiC6Kgg3FpFZvgwGcswsCRtp4aBP2fzuXRQPizuN/~open/cam` (length 55)
- kind `open`, publish `alice/**`, subscribe `**`
- jti `pVKHV4l5e7FRu5UnWE15UA`, exp `1795931678`

The driver sets `x-mjolnir-root` to that root on `/whip/`, `/whep/`, and `/admit`. `pages/rtc.js` is unchanged. There is no media-auth bypass.

## What played

Disposable relay on `127.0.0.1:19471`, product edge on `127.0.0.1:18471` dialing `https://mj131-proof.test:19471`. The name is a temporary `/etc/hosts` line removed when the script exits (`hosts_clear` after the run). Certificate is an end-entity ECDSA P-256 leaf, 12 days (2026-11-29T05:39:07Z through 2026-12-11T05:39:07Z), `CA:FALSE`, SAN `DNS:mj131-proof.test` and `IP:127.0.0.1`. DER sha256 `325a89d5e2d2530f9efd58c9e35e050dd6b477f75141342ba40839a73c705248`. Chromium pins that hash from `/certificate.sha256` on the same port. WebSocket fallback is off and is not the success path.

Edge log: `connected version=moq-lite-06 transport=webtransport`, then `whip publish accepted broadcast=alice/cam cap=2500000`.

Publisher is the harness page, fake-capturing `testsrc2` 1280×720 and a 440 Hz wav. The watch page opens after `connectMs` (VP8 287 ms, H.264 2 ms). Two samples:

| codec | video frames | tone | picture | catalog |
| --- | --- | --- | --- | --- |
| VP8 | 27 → 74, then 164 | 439.453125 Hz | left `[0,217,3]` right `[255,39,253]`, then 640×360 after the constraint | `0.vp8` / codec `vp8` / description null, before and after |
| H.264 | 25 → 71, then 161 | 439.453125 Hz | 1280×720 left `[0,216,2]` right `[255,39,253]`; after constraint 640×360 left `[131,129,129]` right `[255,39,253]` | before `0.avc3` codec `avc3.42c020`; after `0.avc3/1` codec `avc3.42c01f` |

`moved` is true for both. `audio.out.stats.frameCount` stayed 0. The tone is an `AnalyserNode` on `audio.out.root` (8192-point FFT at 48 kHz; bin of a 440 Hz sine is 439.45 Hz).

## H.264 identity

The constraint is `applyConstraints({width:640,height:360,frameRate:30})`. Sender settings after it are width 640, height 360, frameRate 30.

The catalog row changed name and codec string: `avc3.42c020` to `avc3.42c01f` (the profile-level-id byte), description stayed null, and the decoded picture size also changed. This run does not say that a size change by itself minted `0.avc3/1`. A width/height-only catalog edit that leaves codec, description, container, and interlaced unchanged is still metadata on the same track. VP8 in this same run kept `0.vp8` and codec `vp8` while the picture went from 1280×720 to 640×360.

## Page hashes

| file | sha256 |
| --- | --- |
| package.json | `914ccae7a4c0cff4c0ccaaff64f271855d53556925a81a60366bbea3a56295e7` |
| index.html | `0135772102ce00c97be060d5e86e41a1993966e64f598616c80d1ee534125c6a` |
| main.ts | `6ac3e5f9ac352a2ac55597953672396ca55719c233ccb9743ed8f8eb9d46f3a2` |
| watch.mjs | `de3b7398f175152e876d1474fbdb71a9003ea39e5f6766c6ff1e871a8b1bbaec` |
| vite.config.ts | `5cd83e4c560b46aab414c4a6522b2e2a32a1c1fdaa5b352341acc5916551d810` |
| fingerprint.py | `fc612da808c8b340ea5ed373bc3ec58d383aa4a64a8530c0fefe9617a5e9192f` |
| run-product.sh | `7ad823de916ef7d2afc451949fbcc8ff5e40e31fc5c62ab605e2f183605618fa` |

Pin `4a6f522483168ace392718d68b58a402533c897d`. Replay: `SRC=/tmp/mj131-src BIN=/tmp/mj131-target/debug bash openspec/changes/add-edge-keyframes/harness/hang-watch/run-product.sh` on the Framework host.

## Sanitized machine extract

Whitelist fields from the run are in `hang-watch-13.1-product.json` (frame counts, picture size and colors, `moved`, `toneHz`, catalog codec and track name, publish timing, and the edge handshake lines). The raw tee is not in git.

| private file | bytes | sha256 |
| --- | --- | --- |
| `/tmp/mj131-src/openspec/changes/add-edge-keyframes/harness/logs/hang-watch-13.1-product.log` | 28250 | `7c265a7a5ac2f1ada6ee8a84a587094ecd7dbd95545f5280b4c068677a0eb597` |
| `/tmp/mj131-product/edge.log` | 4759 | `50181e6cfc4b4ddbbac9bb576a813a3646c5973f669d9c730590728c1139f79b` |

Both private files contain zero bearer-prefix substrings. The tee’s script tail did not keep the ALPN line; that line is from `edge.log`: `connected version=moq-lite-06 transport=webtransport` at `2026-11-29T05:44:39.320854Z`, then two `whip publish accepted` lines at cap `2500000`.

After this extract, `/etc/hosts` had no `mj131-proof.test` line. Listeners on 18471, 19471, 18125, and 18126 were the proof’s own `/tmp/mj131-target/debug/mjolnir-relay` (pid 461840) and `mjolnir-edge` (pid 468473). Those two were stopped. No other `mjolnir-edge` or `mjolnir-relay` process was signaled. Vite, the pages server, fingerprint helper, and Chromium were already gone.
