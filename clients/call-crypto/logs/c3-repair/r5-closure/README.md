# R5 closed graph (C3 server/build review R5) — receipts

`page/closure.mjs` replaces finalize's regex closure. Served set = what the bundler's own graph
(`bundle.json`, emitted by vite.config.ts at generateBundle order "post") reaches from the shell,
plus the declared HOSTED worker/worklet files. Every loading form is PARSED with the pinned
acorn 8.19.0 / lightningcss 1.33.0 (both in bun.lock; loaded from `--pin-root`, no new dependency)
and refused unless it is a recognized literal graph edge. Rules and limits: closure.mjs header.

| receipt | what | rc |
|---|---|---|
| closure-test.log | `MOQ_ROOT=… node --test page/closure.test.mjs`: positive fixture with every real form + 32 mutants, each refused with its own error | 0 (33/33) |
| build-page.log | real frozen build at the pin through the new finalize; check-page OK, build 0cf22836cd2b89820a5e, 18 assets | 0 |
| build-test.log | `CALL_PAGE_DIR=<that build> node --test page/build.test.mjs` | 0 (13/13) |
| real-R0 | unmodified raw Vite output → same build id 0cf22836cd2b89820a5e | 0 |
| real-R1 | real app chunk + `import("/unmanifested.js")` (review probe) | 1, nothing written |
| real-R2 | real app chunk + `new Worker("/missing-worker.js")` (review probe) | 1 |
| real-R3 | real style.css + `url("/missing.png")` (review probe) | 1 |
| real-R4 | `@import "x.css"` | 1 |
| real-R5 | hosted render-worklet.js removed | 1 |
| real-R6 | bundle.json removed | 1 |
| real-R7 | `navigator.serviceWorker.register(u)` | 1 |
| real-R8 | computed `import(u)` in index.js | 1 |
| real-R1..R3.HEAD-finalize | the SAME three probes through HEAD finalize.mjs (bundle.json removed, which it does not read) | 0 — artifact written: the gap, reproduced on this bundle |

Mutations: R1/R2/R7 append to the real `app-*.js`, R8 to `index.js`, R3/R4 edit `style.css`.
Found on the way: the hosted URLs are `new URL(\`capture-worker.js\`, base)` (backticks); the old
regex only matched double quotes, so neither finalize nor the build.test spot check saw those three
edges. The spot check is relabelled as such and now matches all quote forms.

Unchanged positive evidence: libav/polyfill/wasm/worklet-blob graph and text refusals (finalize
steps 2 and 4). Not claimed: a general JS sandbox; URLs assembled at run time by non-loading APIs.

## Artifact path at 595c2ea0 (`artifact/`)

| receipt | what | rc |
|---|---|---|
| accept-run.log + accept-P*.{log,rc}, accept-S.* | `scripts/artifact.test.sh` at MJOLNIR_REV=595c2ea0: P0 produce, P1/P2 byte-identical, P3 bun zip / P4 node / P5 tampered cache / P6 existing out refused, S stage OK | 0, ALL OK |
| produce-a.log, produce-b.log | two independent produces: build fac33f223f1a29a0e9ba, tars byte-identical (SHA256SUMS, provenance.json kept) | 0 |
| test_artifact.log | `ARTIFACT_DIR=<produce a> python3 -m unittest scripts/test_artifact.py` | 0 (15 run, 0 skipped) |

Finding: `build-page.sh` on the WORKING TREE produced build 0cf22836… from the same sources
(sources sha a4b4d52c… equal). The chunks hold identical code and line counts but a different
module order (owner-token code at token-line 10 vs 4198), so identifiers and chunk hashes differ.
Module order follows how the tree is resolved (repo path + symlinked node_modules vs the
producer's archived tree + fresh install). The producer is the reproducible path; a working-copy
build is a development convenience, not a reproducibility claim.
