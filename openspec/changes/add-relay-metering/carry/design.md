# Carry design

Preparation. The fixture Book in the spikes is a test ledger. It is not this design. Production state lives in the relay process and the mint process, one fixed struct per owner, as ADR 0021.

## Book

Key: canonical 32-byte owner. Cap `MJOLNIR_RELAY_MAX_OWNERS` = 4096. No eviction. A full table refuses new owners and does not reset a live row. Idle retention is not a second quota. Restart zeroes rows and bumps the export generation. Reconnect does not.

Room breakout: at most 64 full roots per owner (`t/<owner>/<room>` and `t/<owner>/~open/<room>`). The root is stored for export. It has no separate byte or session budget. Quotas add across both kinds. A 65th root sets `rooms_collapsed` and still charges the owner totals.

Each owner row holds:

- session count, cap 64
- pull count, cap 48
- ingress and egress residue, rates 32_000_000 and 64_000_000 bit/s, burst 2000 ms (8_000_000 and 16_000_000 bytes)
- outstanding = reserved and not yet committed, released, or settled
- debt = written bytes not yet settled and not released
- mint success tokens and the separate failure-attempt budget (60/min, burst 10), plus in-flight sign work (4 per owner, 32 process-wide)

Lock order stays owner quota mutex, then model locks. Callbacks are synchronous, bounded, non-reentrant, and non-unwinding. They do not run under the session mutex or the model lock. Poison closes that session only.

## Refill, residue, debt

Refill is serialized on the owner row. A rate change refills at the old rate up to the change, then clamps. Flag off and flag on both keep residue. Missing numbers with the flag exactly `true` refuse new work for every tenant and do not revoke the host.

Zero residue blocks new reserve. It does not refund debt and it does not settle late acks early. A reserve that does not fit is not written, counts as dropped, and closes the session whose charge failed. Other owners and other sessions of the same owner stay up. Confirmed unwritten remainder releases once. Settled bytes never release. FIN or drop is not a refund. A finished transfer of N bytes is N, not N+1.

Late settlement subtracts debt only. It cannot drive residue above the burst cap. Outstanding must be 0 after the session's last release. Debt may outlive the session until the snapshot records it or the process restarts.

Datagram size above `max_datagram_size` returns before reserve and is not a release. A transport `Ok` that drops an older datagram inside iroh is not a refund. The production path uses the real `Err` arm. It does not compile the labeled injection.

## Session enforcement

WebTransport: one admit on the shared `Admission` after the verified grant and before SETUP OK. `supervise` drops that guard. Iroh: the same `Admission` across setup and `run`. A pooled edge connection is one relay session. The edge must not count it again.

Pull: begin on the 0→1 edge of subscribe and fetch together. A datagram wire demand holds that edge. A passive local consumer does not. Terminal Unauthorized is per request, before new payload. No session-wide refusal generation.

Profile: `set_lite06_only(true)` before listen when the flag is on. Supported bindings are QUIC WebTransport and loopback Iroh at moq-lite-06. WebSocket, IETF, and other lite versions stay out of this carry.

## Snapshot

Export every 60 seconds. At most 4 MiB per batch, at most two pending snapshots, drop the older pending snapshot on backpressure, root detail at most 4096 bytes. Best-effort. Not a durable ledger. The export is a complete generation: a consumer that sees generation G does not mix rows from G-1. The fixture Book's vectors are not this snapshot.

## Stages

1. This text. No pin change.
2. Parent architecture review of this directory. Send-back stops activation.
3. Activation, only after that accept: private moq rev containing the runtime column, product book behind the flag, vendored webrtc checked for crate identity, `NOTICE` line, default features unchanged.
4. Acceptance tests below. No new wire. No second proof of an accepted seam.
5. Deploy is not a stage of this proposal.

## Acceptance tests that already exist

Recompile the retained fixtures only as scratch, feature opt-in. Do not add them to the default test graph.

- Account: full 32-byte owner, protected/open/wide share one id, malformed root allocates nothing (`review8390c00d`).
- Profile: lite-06 known-N on WebTransport and Iroh; lite-05 fails before SETUP (`review098d0365`).
- Admission: same owner blocked across both transports; supervise owns the guard (`review75c807d8` and the setup-ownership accept).
- Pull gate and held query: `reviewca725278`, `review01bb4b09`.
- Datagram demand, scale-less delivery, pending queue, replace-once: `review8da8b6b2`, `reviewfb1ce987`, `review7d5ec93e`, `reviewaeb28012`.
- Scripted datagram `Err` releases once: `c6cc42da`. Injected composition stays the labeled seam in `review02c7682f` and `reviewcf83d67b`, not a new adapter-Err test.
- Writer remainder, canon conflict, post-reserve abort, partial FETCH: `review4e68b6f3`, `review7b15454a`, `reviewed6638ea`.
- Weak abort: WebTransport and Iroh reader `Cancel`, other owner receives the payload (`reviewe1fee97a`, `review8e1c1600`).
- New product tests, not new wire: flag off is today's relay; flag on with a missing number refuses new work; owner 4096 accepts and 4097 refuses; snapshot generation bumps on restart only; unaffected owner counters stay put when one session closes.

## Consolidated artifact

A single production patch is not in this commit. Stripping 106k of `hook` plus later overlays without a compile would invent a delta the finalcheck did not hash. The reproducible evidence artifact is [`apply-evidence.sh`](apply-evidence.sh). It checks the 31 SHA-256 values, applies them to a copy of the base, and leaves the repo pin alone.
