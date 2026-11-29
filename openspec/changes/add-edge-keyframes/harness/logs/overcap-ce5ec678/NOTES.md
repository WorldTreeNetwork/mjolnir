# ce5ec678 over-cap log, not a close

Copied from Framework `/tmp/mj134-overcap` after the run. No second run. No JWT in these files. Relay log left on the machine because it was not checked for token text.

## Runtime

- Fixture source sha256 `7f138bd74a2ca4192993917abf643ecc14aedcae1713604d2fa20300b6eb64d6`, same bytes as `df768bde:openspec/changes/add-edge-keyframes/harness/overcap/src/main.rs`. Cargo.toml `3b4cc1115b5ff083b3a571983a5e942ba3b739cd4aa00fc17f1f658ddbfb28a8`.
- Publisher binary sha256 `4b5de3ce1d01a7e7f1b832c1d202fd817925466057f2833bb3b4d2e1543d85c5`, mtime `2026-11-29 16:02:50Z`.
- Edge binary sha256 `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`, Build ID `9f240ec1a7028548fec698bdef9baa065ed28f19`. See `hashes.txt`.

## Command

`EDGE_BIN=/tmp/mj132-target/release/mjolnir-edge EDGE=http://127.0.0.1:18481 ROOT=t/cGfHiC6Kgg3FpFZvgwGcswsCRtp4aBP2fzuXRQPizuN/~open/cam EDGE_LOG=/tmp/mj134-overcap/edge.log MEDIA_PORT=24711 /tmp/mj134-overcap-target/release/overcap-publisher`

Auth headers were `Authorization` and `x-mjolnir-root`. Bearer values are not in this directory.

## Raw file sha256

- `edge.log` `f5af51b757f025ad41da5f96cf2c2e752abe3de48b8f208e92b16ffb2479c540`
- `publisher.out` `e6564b2a2c74503479a044d3500146dfb7940165c82e04ebf1cdd754e6d7d289`
- `publisher.err` `2f677fced8bbf29b5a6e58ad86ee1f9d05eb4bfea2d404a61bd533beb8c0571a`
- `hashes.txt` `39d889e6338a030b1babd456cf34b49c827d4e0658e6e077fd131dc89979a0ad`

## What the bytes mean

`hog_payload_bytes=16837000` is `16837 * 1000`. The fixture increments that counter when `Import::decode` returns, on a 2 ms timer, including time before the WHIP session is carrying RTP. 16837 steps is 33.674 s of local imports. The edge accept for `hog/cam` is `16:02:52.236878Z` and `session ended` is `16:03:20.259136Z`, which is 28.022 s. The edge log has no ingress byte counter, so this record does not state an overshoot.

The cap line and the session-ended line name `cap=2500000` and `role="whip server"`. They do not name a broadcast, instance, or span. The accept lines do: control `760062dec70e5e2b3aaf36f12fd2bd9b`, hog `fa7e7dd5560a5d0b55e635802d226079`.

`session finished sessions=1` at `16:03:20.270887Z` means one session object was still in the pool when the closed runner finished. At `16:03:33.299885Z` the log says `expired token dropped legs=1 sessions=0`, beside `connection closed err=cancelled`. The publisher's UDP windows start after the hog task returns at `16:03:44Z`, which is after `sessions=0`. Length-240 packets there show the control client was still writing UDP. They do not show the edge still serving that leg.
