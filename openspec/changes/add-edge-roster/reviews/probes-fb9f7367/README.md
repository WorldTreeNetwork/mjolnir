# Exact fb9f7367 review evidence

All production sources came from a disposable `git archive fb9f7367ff1622ea11590c881e7e89c445f8ca3e`. No checked-out product code or historical evidence was edited. The review overlays append tests only. `install-extra.py` retains the already accepted positive Lite06 absent/present adaptation of the old no-absent assertion.

```sh
review_root=$(mktemp -d /tmp/roster-review-fb9f7367.XXXXXX)
git archive fb9f7367ff1622ea11590c881e7e89c445f8ca3e native/mjolnir_relay native/vendor/moq-webrtc native/mjolnir_room | tar -x -C "$review_root"
python3 openspec/changes/add-edge-roster/reviews/probes-56ded759/install-extra.py "$review_root"
python3 openspec/changes/add-edge-roster/reviews/probes-fb9f7367/install-matrix.py "$review_root"
npm --prefix "$review_root/native/mjolnir_room" test
ROOM_SOURCE="$review_root/native/mjolnir_room/src/room.js" node --test openspec/changes/add-edge-roster/reviews/probes-fb9f7367/browser.mjs
CARGO_BUILD_JOBS=1 cargo test --locked --manifest-path "$review_root/native/mjolnir_relay/Cargo.toml" --no-fail-fast --lib --test review_roster --test roster_bounds --test roster_http
CARGO_BUILD_JOBS=1 cargo test --locked --manifest-path "$review_root/native/mjolnir_relay/Cargo.toml" --test edge_tls --test iroh_expiry --test webtransport
cargo test --locked --manifest-path "$review_root/native/mjolnir_relay/Cargo.toml" --lib review_watcher_drop_releases_dup_fds
```

An existing local `CARGO_TARGET_DIR` may be reused. No remote/Framework runner is needed. Original baseline browser probes are in `probes-56ded759/browser-new.mjs`; this review's browser file copies them and adds focused probes. Its expected outcome on fb9f7367 is 22 pass, one failure. Confirm the regression control without editing either production version:

```sh
git show 56ded759:native/mjolnir_room/src/room.js > "$review_root/prior-room.mjs"
ROOM_SOURCE="$review_root/prior-room.mjs" node --test --test-name-pattern='old PC track callback cannot target a retry' openspec/changes/add-edge-roster/reviews/probes-fb9f7367/browser.mjs
```

`rust-retry.log` includes the full 71-test library/overlay pass and 9 integration probes, plus the first bounds heartbeat failure. `heartbeat-repeat.log` passes the unchanged heartbeat alone; `bounds-repeat.log` passes the complete bounds suite. `rust.log` preserves the initial ENOSPC compile failure. `integration.log` covers TLS/Iroh/WebTransport. `watcher.log` runs the descriptor probe alone. Room and expanded browser logs retain actual results, including the single blocking regression and prior-version positive control.

`builder-media-report.json` is inspected supplied evidence, not an independently rerun browser result. `source-sha256.txt` records the exact production, fixture and driver hashes. The four production hashes match the builder's `.14` comment. The report itself contains no source hashes or duration; this review does not manufacture either provenance field.
