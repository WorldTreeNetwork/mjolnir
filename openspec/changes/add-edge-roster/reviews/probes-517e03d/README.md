# Exact-517e03d review probes

These are deliberately failing acceptance probes, not product fixes. See the parent review for interpretation, especially the EOF diagnostic and unresolved replacement-wire gap. Existing full-suite results are in `baseline-*.log`; independent acceptance results are in `probes-*.log`.

Export the exact revision into a new temporary directory, keeping the three native paths together:

```sh
review_root=$(mktemp -d /tmp/roster-review-517e03d.XXXXXX)
git archive 517e03d9b4755a16a5115397e7c5e54671ff6b5e native/mjolnir_relay native/vendor/moq-webrtc native/mjolnir_room | tar -x -C "$review_root"
```

Run baselines before adding tests:

```sh
cargo test --locked --manifest-path "$review_root/native/mjolnir_relay/Cargo.toml"
npm --prefix "$review_root/native/mjolnir_room" test
```

From the repository root, add/run review-only tests:

```sh
python3 openspec/changes/add-edge-roster/reviews/probes-517e03d/install-rust-probes.py "$review_root"
cargo test --locked --manifest-path "$review_root/native/mjolnir_relay/Cargo.toml" --no-fail-fast --lib --test review_roster review_
ROOM_SOURCE="$review_root/native/mjolnir_room/src/room.js" node --test openspec/changes/add-edge-roster/reviews/probes-517e03d/browser.mjs
```

The reviewer reused the existing `native/mjolnir_relay/target` through `CARGO_TARGET_DIR`; this is optional. Do not run the installer on the shared checkout. It copies the disposable-relay fixture setup from the exact test source, broadens only the fixture publisher's grant so negative filtering/overflow tests actually publish their inputs, and appends private unit tests. It does not change implementation bodies. `capacity.rs` uses the existing delayed-test-dial seam; the remaining integration tests use real authenticated MoQ sessions and either real TCP HTTP/1 or the actual HTTP/1 adapter over controlled duplex I/O. The settled-media-ref probe uses `Edge::attach`, not RTP.

The browser harness uses real ReadableStreams and the exact client module, with controlled admission/media responses and PC objects. It does not prove browser decoder/media behavior. All test processes use disposable local resources; no production service or Framework lane is involved.
