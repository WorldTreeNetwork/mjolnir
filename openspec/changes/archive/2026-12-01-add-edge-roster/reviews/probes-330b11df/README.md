# Exact 330b11df narrow re-review

Production sources exported with `git archive 330b11df native/mjolnir_room` into `/tmp/roster-review-330b11df`. No product edits.

```sh
npm --prefix /tmp/roster-review-330b11df/native/mjolnir_room test
ROOM_SOURCE=/tmp/roster-review-330b11df/native/mjolnir_room/src/room.js node --test openspec/changes/add-edge-roster/reviews/probes-fb9f7367/browser.mjs
ROOM_SOURCE=/tmp/roster-review-330b11df/native/mjolnir_room/src/room.js node --test openspec/changes/add-edge-roster/reviews/probes-330b11df/narrow.mjs
```

Results: 59/59 package, 23/23 unchanged reviewer probes, 4/4 new narrow probes. `narrow.mjs` reuses the prior review harness and adds four independent positive/negative controls. These are Node callback simulations, not real browser reruns. `prior-control.log` runs the same four probes with ROOM_SOURCE pointing to an export of fb9f7367 room.js; both retry cases fail, both new-lease cases pass.
