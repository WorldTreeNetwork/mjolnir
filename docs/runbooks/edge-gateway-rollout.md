# WebRTC edge rollout (preparation only)

This is not a deployment approval and not a release acceptance. Nothing
in this file authorizes `systemctl enable`, a certificate request, a DNS
name, or a copy onto `45.76.77.97`.

`./scripts/deploy.sh --gateway` installs the sites gateway
(`mjolnir-gateway`). It does not build or install `mjolnir-edge`.

## What is live (read-only, 2026-11-29)

On `root@45.76.77.97`, no mutation:

| unit | enabled | active | binary |
| --- | --- | --- | --- |
| `mjolnir-relay` | enabled | active, UDP `0.0.0.0:443`, user `mjolnir-relay` | `/usr/local/bin/mjolnir-relay` sha256 `1178ab385edc16567d9c7a37bf3bf5bf3029c3c9f7bf0af888d8d207027c57d2` |
| `mjolnir-gateway` | enabled | sites gateway, not the WebRTC edge | (not hashed here) |
| `mjolnir-edge` | unit not installed | no `/usr/local/bin/mjolnir-edge` | none |

`/etc/mjolnir-relay/relay.env` has `MJOLNIR_RELAY_ENABLED=true` and
`MJOLNIR_RELAY_HOST=media-relay.worldtree.network`. Leave both as they
are until a separate relay approval. The `.13.1` proof used a disposable
relay, not this process.

## Hashes that are not the deploy candidate

| artifact | sha256 | why it is not current |
| --- | --- | --- |
| Accepted local gateway `mjolnir-edge` at `4bd94d1d` | `57a21527cd79204d23354337b957ec7efc1240d6f2ba0bf4b4e71f9b9900e343` | Ancestor of HEAD, but `native/mjolnir_relay/src` and `native/vendor/moq-webrtc` both changed after it. Vendor `34e078d` is one of those commits. |
| Proof debug edge at `ed203461` | `10e63295b99988287710f58fd3c3071e4a28ef85fe3d132347d57e3876ad091b` | Unoptimized. Not a release profile. Not installed. |
| Proof debug relay at `ed203461` | `7d892889a5c320d84aee40f9c2ede5918154729b7f0a4e4938f44d511c383b28` | Same. The live relay hash above is a third binary. |
| Live relay | `1178ab38…57d2` | Production UDP 443. Do not replace it under this prep. |

`34e078dcce209f7a1dfdd11e963d286c93ad33e9` is an ancestor of HEAD
`a6dceef5a1bc5bb15a35ac3c282a673aa04249e6`. A binary built before that
commit does not contain the accepted join watcher. Rebuild and retest
from the commit that will be installed. Do not cite `57a21527` as that
build.

## Artifact recipe (do not run against production)

Toolchain intended for the release build: Rust **1.95.0**,
`x86_64-unknown-linux-gnu`, `cargo build --release --locked --offline`
of bins `mjolnir-edge` and, only if a relay rebuild is separately
approved, `mjolnir-relay`. Cap jobs with `CARGO_BUILD_JOBS=1`. Record
`sha256sum` and `readelf -n` Build ID of the binaries that will be
copied. The `.13.1` debug hashes do not satisfy this step.

Edge process environment, from `native/mjolnir_relay/src/bin/mjolnir-edge.rs`.
Defaults keep it off the public internet:

| variable | prep value |
| --- | --- |
| `MJOLNIR_EDGE_BIND` | default `127.0.0.1:8444`. A public bind is a later approval. |
| `MJOLNIR_EDGE_RELAY` | `https://media-relay.worldtree.network` only after a compatibility test against the **installed** relay hash. The proof dialed a disposable relay. |
| `MJOLNIR_EDGE_KEYS` | `/etc/mjolnir-relay/relay-keys.json` (the live public set). |
| `MJOLNIR_EDGE_TLS_ROOT` | unset uses platform roots. Set it only for a named relay certificate. Do not create a certificate in this prep. |
| `MJOLNIR_EDGE_ORIGINS` | explicit page origins. No wildcard. |
| `MJOLNIR_EDGE_MEDIA` | unset until the media address is chosen. |
| `MJOLNIR_EDGE_MAX_TTL` | same ceiling as `MJOLNIR_RELAY_TOKEN_MAX_TTL` (3600 if that line is absent). |

There is no systemd unit in this repo for `mjolnir-edge`. Writing one
is part of the approval, not this prep. Do not `systemctl enable` it.

Mint stays the controller path in `docs/runbooks/edge-relay.md`:
`POST /api/relay/rooms/:room/participants/:participant/token` with
`kind=open` or `kind=protected`. Open root is
`t/<owner>/~open/<room>`. The edge requires header `x-mjolnir-root`
equal to the token root. Private key
`/var/lib/mjolnir/relay-mint/current.jwk` mode `0600` root. Public set
root-owned. Open rooms still get no TURN username until class `c2`.
Logs must not contain the bearer. The `.13.1` tee was kept off git for
that reason.

## Rollback

Edge is not installed, so the rollback of an edge that was never
started is "do not start it". If a later approval starts one:

1. Stop only that `mjolnir-edge` unit. Do not restart `mjolnir-relay`
   or `mjolnir-gateway`.
2. Leave `MJOLNIR_RELAY_ENABLED=true`. Disabling the relay is the
   relay runbook, and it removes the public UDP 443 service.
3. Tokens already minted stay valid until their own `exp`. There is no
   per-participant kick.
4. Restore the previous `mjolnir-edge` binary only if one had been
   installed. Today there is no previous edge binary.

## Gates still open

Human, before any copy to the server: approve the release commit,
approve whether the edge dials the live relay or a new one, approve a
public bind and origin list, and approve any certificate or DNS name.

Autonomous, still required and not done: rebuild the release binaries
from a commit that contains `34e078d`, retest Mint open-room WHIP on
**those** binaries, prove ingest over-cap termination
(`mjolnir-rurh.13.4`), and produce the Ubuntu 24.04 build of that same
commit. Upstream `just ci --all` (`.12.1.1`), Safari on a phone
(`.15.1`), and three networks (`.15.2`) stay open and are not edge
install steps. Hook phase C is scratch and is not in this tree.
