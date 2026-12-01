# Narrow final R1 proof review of 01bb4b09

**Verdict: ACCEPT the held-query-across-refusal gap only.** This resolves the sole send-back in `reviewca725278.md` / `f4536a8f`. Prior accepted R1/R2 conclusions remain intact. R3 datagram-only SubscribeServe guarding remains next; this is not full-meter-gate acceptance.

Reviewed exact `01bb4b09b0210e280f99130c576921d1ac7a851e`, repository/OpenSpec instructions, bd prime, and mjolnir-rurh.4. Review document and bead only. No source, pin, task-checkbox, closure or deployment changes; no subagents, heavy builds or remote runtime access.

## Independent checks

Reconstructed upstream `4a6f522483168ace392718d68b58a402533c897d` from local Cargo Git objects into a fresh temporary directory. All eighteen overlays apply with `patch --batch --fuzz=0`: the seventeen predecessors recorded in reviewca725278, then resolving-hold with `-p1`. Exact SHA-256 matches:

- Resolving hold: `389c294220c1b9cba3fbe2dbbfe9790d5a6323cc5c1a55f8dc978e35674bb603`.
- Fixture: `8dafa02b649540ada8303eb2730b868164be09c915b4b3e5c45f6265fdb3a54c`.
- Frozen pull proof: `e069c4cc804557a13df624b7a5b39d15dfbccaa8c3dc0b830f2719e185698f6b`.
- Frozen pull gate: `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8`.

Pull-slot `f03bbb40…`, historical refusal `9efab972…`, and quota-abort `e56a78ea…` also match their prior hashes. The commit changes only the new scratch overlay, this fixture, and its evidence/task record. The accepted admission gate is unchanged.

Framework CARGO_STATUS=0, one pass / 0.92s, ten filtered, binary `pull_lifetime-d9f3ff51dccabd1e`, job `2026-12-01T01:35:19Z`–`01:37:55Z` remain **builder-reported**, not independently rerun. Independent verification here is source inspection, artifact hashes and clean patch application.

## Why the barrier discharges the finding

Fixture `pull-lifetime.rs:1314–1344` arms the side path, drives the same pinned info future while awaiting the explicit relay arrival, then awaits terminal refusal on probe_main before release. The arrival is emitted inside `Resolving::poll_ok`, with a stored waker and an unconditional Pending while held. In reconstructed `lite/publisher.rs:2097,2114,2149`, TrackInfoServe creates and polls that resolver before buffering TRACK_INFO. This is an actual request-processing barrier, not inference from the extra client Pending assertion.

The token is the address of the session's live `Arc<PullGate>`, not an account id shared by several sessions. Session constructors allocate distinct gates; scopes clone the session context. The refusal hook runs at Subscribing's actual Refused arm. After observing terminal request-local Unauthorized, the fixture requires that refusal token equal the arrived token and that the hold remain armed, unreleased, uncancelled and have a waker. Thus a resolver on a client, publisher, or different reader session cannot satisfy the identity assertion. A dropped resolver marks cancellation and cannot satisfy the held assertion. Returning Pending does not block the session worker from handling the other stream.

Only after those assertions does release wake the resolver. The same pinned info future must finish within eight seconds. In the fixed arm it returns Ok; the probe session remains live, the holder releases its slot, and an explicit retry on the same probe reads a newly appended frame whose payload is exactly `[0x71]` (`:1353–1373`). No sleep orders arrival, refusal, or release. The 400ms closed-session timeout is only a liveness checkpoint.

The red arm is an explicit test-only emulation of the removed session generation, not a claim to rerun the historical patch wholesale. It snapshots generation at arrival and bumps it only when the refusing gate matches that token. After release, that path/token's resolver returns Unauthorized. The result is taken from the same info future, and the helper returns false only after validating request-local Unauthorized (excluding Cancel and Session). The outer test requires false for red and true for fixed. There is no catch-unwind converting an unrelated panic into a successful red control; timeout, join failure, premature info, wrong-session refusal, cancellation, or wrong error fail the test.

## Feature and cleanup limits

The new feature defaults off, the relay feature forwards to moq-net, and every added production-source hook/helper/Drop implementation is cfg-gated. It does not alter the accepted gate machine. The scratch seam has one fixed Hold slot, one path string and one waker, with no per-request map. Arrival waiting has an eight-second deadline on a blocking worker; the resolver returns Pending rather than waiting on the condvar. Resolver Drop marks cancellation; it does not itself clear the whole slot. The fixture's RAII guard disarms on normal return or unwind, clears the slot and takes/wakes the retained waker outside the mutex. Red and fixed run sequentially. This establishes the bounded single-query fixture seam; it is not a general concurrent hold service or a global heap measurement.

No minimum source fix remains for this narrow gap. Preserve the prior accepted rows and keep mjolnir-rurh.4 open for R3 and the remaining full gate. No carry decision, pin move, closure or deployment follows from this acceptance.
