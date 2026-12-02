# Production moq carry

What `../moq-carry.sh` (and so `scripts/build-native.sh relay`) consumes. Nothing here depends on `openspec/`.

| File | SHA-256 | Role |
|---|---|---|
| `runtime.patch` | `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070` | accepted runtime patch over public moq `4a6f522483168ace392718d68b58a402533c897d`; tree `414417c3c6e3499ff972e57ca99579f5d074ba0a` |
| `runtime-setup-account.patch` | `2551387c7fc5d42a786b881426a58dc6d1c88287098e5be4f844a951b5ec4e66` | accepted successor delta; tree `205fc771098e7e2a73aac400d9466a9f7c6adf61` |
| `consumer-graph.json` | `ea0b2a646a352195…` | reviewed dependency graph (moq tree `c107fb07`, lock `449efdac…`, relay and vendor trees, iroh 1.5.0, iroh-live `747b1bd`) |
| `source-gate.sh`, `verify-tree.py` | as accepted | clean-checkout gate and consumed-file tree verifier |
| `reproduce-runtime.sh` | | the production branch of the accepted `reproduce.sh` (base fetch, `runtime.patch` hash, webrtc and scratch-feature refusals, tree `414417c3`) |

**Provenance.** The patches, graph, gate, and verifier are byte-identical copies of the accepted files in the `add-relay-metering` change record (`carry/`), copied before that change was folded. The change record keeps the full history: reviews, evidence, `reproduce.sh` with the test overlays (`test-overlay`, `repair-test-overlay`, `runtime-r4*`), and the overlay trees. Production does not read those.

**Rule.** The bytes here are accepted artifacts. Change them only through a reviewed carry change that updates the hashes in `../moq-carry.sh` and this table.
