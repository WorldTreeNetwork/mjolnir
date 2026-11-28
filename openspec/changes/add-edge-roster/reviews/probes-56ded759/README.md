# Exact 56ded759 review evidence

Production source comes from `56ded7592d68c09baa41a24b8a8bc50791f1bae6`; overlays append tests only. No historical probe or implementation file was edited. The one changed historical expectation is the accepted Lite06 replacement pair: assert absent then present rather than seamless continuity.

```sh
review_root=$(mktemp -d /tmp/roster-review-56ded759.XXXXXX)
git archive 56ded7592d68c09baa41a24b8a8bc50791f1bae6 native/mjolnir_relay native/vendor/moq-webrtc native/mjolnir_room | tar -x -C "$review_root"
npm --prefix "$review_root/native/mjolnir_room" test
python3 openspec/changes/add-edge-roster/reviews/probes-56ded759/install-extra.py "$review_root"
CARGO_BUILD_JOBS=1 cargo test --locked --manifest-path "$review_root/native/mjolnir_relay/Cargo.toml" --no-fail-fast --lib --test review_roster review_
ROOM_SOURCE="$review_root/native/mjolnir_room/src/room.js" node --test openspec/changes/add-edge-roster/reviews/probes-56ded759/browser-new.mjs
```

Optional `CARGO_TARGET_DIR` can reuse the local relay cache. No server/Framework/deploy lane needed. Run the FD probe alone to avoid other tests changing the process FD count:

```sh
cargo test --locked --manifest-path "$review_root/native/mjolnir_relay/Cargo.toml" --lib review_watcher_drop_releases_dup_fds
```

`baseline-rust.log` contains the 47 unchanged library tests **plus five appended historical private probes** (52 total), and both three-test integration suites. The original installer ran before compilation finished; no implementation body was changed. `probes-rust.log` has 14 passes / 3 failures (the first snapshot-byte probe used a sized buffer). `queue.log` reruns all three queue probes with the stronger real valid 40-member escaped JSON snapshot: one pass / two failures. `watcher.log` separately passes 64 create/drop descriptor cycles. `drain-repeat.log` independently repeats the held-write drain failure.

`new-browser.log`: 11 pass / 7 fail. Four failures are async ownership, three are identity/JSON bounds. PC/admission responses are controlled fixtures; this does not prove decoder behavior. `prior-browser.log`: all nine historical probes pass. `baseline-browser.log`: all 52 package tests pass.

`builder-media-report.json` and `builder-claims.txt` are preserved supplied evidence from `/tmp/roster-browse-517/report.json` and `/tmp/roster-bd.txt`, inspected but not independently rerun. Their source hashes match the reviewed production files. See the main review for the abort/reconnect measurement gap. These are local functional observations, not .15 release-matrix acceptance.
