# WebRTC edge rollout (preparation only)

WorldTree Edge serves Iroh discovery on UDP 7842 and relay WebSockets on TCP 443 at `edge.worldtree.network`. For its configuration and operating procedures, see the [WorldTree Edge runbook](iroh-relay.md).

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

## Test candidate `3a20ef70` (not an install)

Full SHA `3a20ef70dd0b68bea474401d761a88497e65375b`. It contains
`34e078d`. Built 2026-11-29 in disposable container `mj132-rel` on
Framework, image `ubuntu:24.04` id `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`,
Ubuntu 24.04.5, glibc `2.39-0ubuntu8.9`. Rust 1.95.0 (`59807616e`,
2026-04-14) from the host rustup toolchain, mounted read-only.
`cargo build --release --locked --offline`, `CARGO_BUILD_JOBS=1`.
`build-essential`, `pkg-config`, `libssl-dev`, and `ca-certificates`
were installed inside that container only. The container exited 0.
The live UDP 443 relay was not replaced.

| binary | sha256 | Build ID |
| --- | --- | --- |
| `mjolnir-edge` | `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf` | `9f240ec1a7028548fec698bdef9baa065ed28f19` |
| `mjolnir-relay` | `782217a0fdb9f2c3fb6a5ec9f57a70d9475761ae9e614110c7ca6254c8d9b80a` | `423c50af44fa14c105a4cdf473be727f1c383b8c` |

Mint open-room Chromium playback against those hashes is in
`openspec/changes/add-edge-keyframes/harness/logs/hang-watch-13.2-candidate.json`.
Both answers carried `b=TIAS:2250000`. That is the sender
recommendation at 90% of the 2_500_000 bit/s cap. The vendor tests
`a_capped_whip_publisher_is_steered_by_remb` and
`a_whip_publisher_past_its_cap_plus_burst_is_closed` passed in the same
Ubuntu image on this tree (8 kbit/s cap, 100 ms burst, test profile,
not the release `mjolnir-edge` process). The product-cap close on the
release process is the `.13.4` record below, not those vendor tests.
Framework slot for the build pass is released. `mj132-rel` is gone.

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

A disabled reviewable unit is in `scripts/systemd/mjolnir-edge.service`.
Authoring that file is preparation. It has no `[Install]` section.
Copying it onto a host, `systemctl enable`, a public bind, DNS, and
certificate creation are not authorized by this prep.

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

## `.13.4` close (bounded, not an install)

Parent closed `mjolnir-rurh.13.4` on the raw logs in
`openspec/changes/add-edge-keyframes/harness/logs/overcap-ce5ec678-hang-rerun/`
(`99a12252`). Edge binary unchanged:
`ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`.

The setup had two WHIP legs on that process. `alice/cam` was Chromium
video plus tone. `hog/cam` was the native sender, audio only. One log
line at `2026-11-29T21:00:43.808325Z` closed a session for cap
`2500000` plus burst. The edge pool went from two WHIP runners to one.
The same Hang page, sampled at that line and again 2s later, moved
video frames `931` to `991` and painted timestamps `32962316` to
`34962630`. A video keyframe `period` was logged at `21:00:45.540982Z`,
after the close. The edge process was still alive. Token `exp` was
`1795986609`, hundreds of seconds after the run.

Hog isolation is that two-leg shape: the only video publisher was the
control leg, the hog published audio only, video frames and a video
period continued after the single close, and the runner count dropped
by one. The cap line does not name a broadcast, instance, or span.
`DELETE` `204` matches a live session or a tombstone, so it is not the
attribution. No ingress counter was read, so no overshoot figure is
claimed. Those two limits are recorded. They are not further blockers
for `.13.4`. No further over-cap run is authorized from this prep.

## Release readiness (candidate only, not approval)

`mjolnir-rurh.13.2` stays open. This section does not approve a copy,
a public bind, DNS, or a certificate.

| item | value |
| --- | --- |
| Test candidate | `3a20ef70dd0b68bea474401d761a88497e65375b` (contains `34e078d`) |
| `mjolnir-edge` | `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`, Build ID `9f240ec1a7028548fec698bdef9baa065ed28f19` |
| Disposable `mjolnir-relay` | `782217a0fdb9f2c3fb6a5ec9f57a70d9475761ae9e614110c7ca6254c8d9b80a`, Build ID `423c50af44fa14c105a4cdf473be727f1c383b8c` |
| Playback | `hang-watch-13.2-candidate.json` |
| Over-cap isolation | `overcap-ce5ec678-hang-rerun/`, parent close of `.13.4` |
| Live relay (do not replace) | `1178ab385edc16567d9c7a37bf3bf5bf3029c3c9f7bf0af888d8d207027c57d2` |

Recorded and not an install: Ubuntu 24.04 release pair of that
candidate, Mint open-room Chromium on those hashes, and the bounded
cap isolation above.

Still a human gate before any copy to `45.76.77.97`: approve the
release commit, approve a public bind and origin list, and approve any certificate
or DNS name. User steer on 2026-12-02 selects the existing production relay,
subject to compatibility checks; that target choice is no longer open. `mjolnir-rurh.13.2` is that approval, and it is open.

Still a platform gate, not an edge install step: upstream `just ci
--all` (`.12.1.1`), Safari on a phone (`.15.1`), and three networks
(`.15.2`). Metering is locally accepted and folded, remains disabled by default, and
is not deployed. Its acceptance does not qualify the gateway against the installed relay. No
`mjolnir-edge` unit is installed.

## Selected target — 2026-12-02

The initial gateway will use the existing production relay after exact-artifact
compatibility checks. The old candidate table above remains historical evidence.
Choose and validate the current release artifact after the pending gateway
repairs; do not replace or restart the live relay to make the candidate pass.
The bounded compatibility and review steps are in `add-webrtc-edge/design.md`
D9 and its tasks. Installation and enablement still need separate approval.
