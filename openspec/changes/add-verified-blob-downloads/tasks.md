# Tasks

See reviews/2026-12-23-contract.md and native/blob_conformance for review evidence.

## `mjolnir-weew.1`: contract and fixtures

- [x] Fresh architecture review accepts this contract. Record it under `reviews/`.
- [x] Shared fixtures cover every positive and negative row in `design.md` § Acceptance matrix, with root, index and response bytes in one file set.
- [x] A second implementation or independently derived bytes confirm the fixtures. bao-tree checking its own output is not enough.
- [x] Door tests consume the fixtures.
- [x] API Proxy consumes them through its iroh adapter, with the 8-byte prefix stripped and checked.
- [x] Recrypt and Hydrate reproduce the root and index bytes.
- [x] The interior wrong-length fixture asserts that decoding succeeds and length is not proven.

## `mjolnir-weew.2`: index at ingest

- [x] Derive the raw postorder index after B2 confirmation, check its root, store it at `proof/v1/b3/{hash}.obao` (`5f45b113`)
- [x] Legacy `.obao` writes do not change it, and a duplicate `PUT` adds no index version (`5f45b113`)
- [x] `mjolnir-blob-repair` rebuilds one index from canonical bytes and refuses an oversize or corrupt object (`5f45b113`)
- [x] Return the `PUT` response without waiting for a builder permit.
- [x] Reserve index scratch before building, and test disk full during a build: object accepted, index absent, scratch removed.
- [x] Fault-inject a stop between object confirmation and index write, and a failed index write. Both leave the object readable and the proof unavailable.
- [x] Race identical `PUT`s and compare every index version written.
- [x] Measure builder memory on an object of at least 1 GiB against the 8 MiB budget.

## `mjolnir-weew.3`: cold ranges

- [x] Use a read-only `RangeSource` that validates the pinned total length and rejects `200`, a wrong `Content-Range` and a short or long body.
- [x] Interval and index planner with checked 64-bit offsets, merging gaps of at most 64 KiB. Test it against brute force on small trees and at 1 TiB offsets without 1 TiB of data.
- [x] Validate index nodes and groups before release, with the empty object handled outside bao-tree.
- [x] Stream with backpressure inside the buffer budgets. One retry per span.
- [x] Scripted origin tests: ignored `Range`, truncation, stall, disconnect, slow reader, changed total length.
- [x] The S3 range path bypasses `objects/` entirely. If a cache-backed reader is added, require eviction and one origin retry for damaged groups.
- [x] B2 fixture run: request counts, bytes and RSS for a cold middle range of an object of at least 1 GiB. Record under `evidence/`.

## `mjolnir-weew.4`: gateway

- [x] Policy interface and a default that denies everything. Test with a counting store that a denial touches no cache, index or B2.
- [x] Read-only router and separate listener. Refuse any non-loopback bind, including with `BLOB_DOOR_ALLOW_NONLOCAL=1`.
- [x] Raw `GET` and `HEAD` for every row of `design.md` D11, plus `If-Match` and `If-None-Match` after authorization.
- [x] Proof endpoint: parameters, headers, status codes, and a cut-off response on late corruption.
- [ ] Compare denial responses byte for byte across present, cached, unindexed and absent objects.
- [ ] Concurrency limits, deadlines and slot release on every exit path.
- [x] RSS with 32 stalled readers against the 128 MiB budget. Record under `evidence/`.
- [x] Runbook: gateway settings, status codes, and that exposure stays disabled.

## Gates

- [x] `cargo test -p mjolnir-blob-door`, clippy and fmt
- [x] Checked all 20 blob manifests with cargo-deny 0.20.2 using locked dependencies and all features.
- [x] Overlay regression: existing door tests pass unchanged

## Handed on

- `mjolnir-weew.5`: record the 2026-12-23 MIT OR Apache-2.0 extraction authorization in the shared library and preserve notices.
- `mjolnir-weew.8`: managed storage, its credentials and its cache namespace.
- `mjolnir-weew.11` and `.12`: the real policy behind the deny-by-default interface.
