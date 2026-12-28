# Production moq carry

What `../moq-carry.sh` (and so `scripts/build-native.sh relay`) consumes. Nothing here depends on `openspec/`.

| File | SHA-256 | Role |
|---|---|---|
| `runtime.patch` | `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070` | accepted runtime patch over public moq `4a6f522483168ace392718d68b58a402533c897d`; tree `414417c3c6e3499ff972e57ca99579f5d074ba0a` |
| `runtime-setup-account.patch` | `2551387c7fc5d42a786b881426a58dc6d1c88287098e5be4f844a951b5ec4e66` | accepted successor delta; tree `205fc771098e7e2a73aac400d9466a9f7c6adf61` |
| `runtime-fetch-count.patch` | `5aa5207cc199064d4c4109b2ac3bf0f220c530eb9ea83d39293940961c1842cb` | delta on `205fc771`: one info line with the upstream FETCH counts; tree `2bf52ec059e049c1318b6ed28992ed1e1f496075`. Re-review accepted, with the per-group count assertion (`mjolnir-rurh.9.2.3`) |
| `runtime-gap-give-up.patch` | `ba3efcce9a4a2a5760c71477fd4ac3b26c56b888229e76f883a57464b044a9fb` | delta on `2bf52ec0`: no FETCH for a gap that is waited out and all but stale; tree `88391e316ca33cb251324bc01cec86320b5a6c87`, what the relay builds. Re-review accepted (`mjolnir-rurh.9.2.4`) |
| `consumer-graph.json` | `25dda3949404748d…` | reviewed dependency graph (moq tree `c107fb07`, lock `55d76002…`, relay and vendor trees, iroh 1.5.0, iroh-live `747b1bd`) |
| `source-gate.sh`, `verify-tree.py` | as accepted | clean-checkout gate and consumed-file tree verifier |
| `reproduce-runtime.sh` | | the production branch of the accepted `reproduce.sh` (base fetch, `runtime.patch` hash, webrtc and scratch-feature refusals, tree `414417c3`) |

**Provenance.** `runtime.patch`, `runtime-setup-account.patch`, the graph, gate, and verifier are byte-identical copies of the accepted files in the `add-relay-metering` change record (`carry/`), copied before that change was folded. The change record keeps the full history: reviews, evidence, `reproduce.sh` with the test overlays (`test-overlay`, `repair-test-overlay`, `runtime-r4*`), and the overlay trees. Production does not read those.

**`runtime-fetch-count.patch`** (`rs/moq-net/src/lite/subscriber.rs`, `rs/moq-net/src/model/track/fill.rs`). When the relay lets go of its copy of an upstream track it logs, at info,

`upstream fetches own=8 forwarded=0 served=0 refused=0 withdrawn=8`

- `own`: sent for a group that only the relay's own readers, which missed it, were waiting on. `forwarded`: a reader's FETCH was waiting on that group. Judged for each group as its FETCH goes out, so a FETCH for one group of a longer gap does not make the rest of the gap `forwarded`, and one that left counts no more.
- Sent means the stream took the whole message. A FETCH given up, or failed, while still buffered is in none of the counts.
- `served`; `refused` (the peer or the session ended it); `withdrawn` (the relay gave up first). `own + forwarded = served + refused + withdrawn`.
- All zeros is a normal line. It tells "no FETCH" from "an older build".
- Counts only: no broadcast, track, group or token. The connection span (`conn`, or `iroh_client`) is on it as on every other line of that session.

**`runtime-gap-give-up.patch`** (`rs/moq-net/src/model/track/miss.rs`). A gap in a live feed is given up as stale, not asked for upstream, when all three hold: the wait for it is at least the reader's age limit, this reader waited it out, and it is within 1 s (moq's `GRACE`; half the limit if that is less) of being stale. Everything else asks as before: a reader's own FETCH, a wait shorter than the limit, a feed that ended before the wait was over, and a gap split later than that margin, which leaves a fill time to be read. A feed that ends at the moment the wait is over changes nothing: the gap is given up. Why: `openspec/changes/add-call-e2ee/reviews/2026-12-27-relay-fetch-and-covered-group-findings.md`.

Both carry their tests. Run them on the materialized tree:

```bash
bash native/mjolnir_relay/moq-carry.sh
cd native/.moq-carry && cargo test -p moq-net --lib --all-features
```

`model::track::test::empty_groups_repay_overhead` and `model::track::test::growth_on_demoted_group_is_billed` fail on macOS with or without these two patches; on Linux the whole suite passes. In a 4 GB VM the test build needs `CARGO_BUILD_JOBS=1` and `--config 'profile.dev.package.moq-net.debug=0'`.

A `native/.moq-carry` left from an earlier tree is refused, not rewritten. Delete it and run `moq-carry.sh` again.

**Rule.** The bytes here are accepted artifacts. Change them only through a reviewed carry change that updates the hashes in `../moq-carry.sh` and this table.
