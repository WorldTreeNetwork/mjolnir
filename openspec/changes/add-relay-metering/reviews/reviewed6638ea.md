# Fresh narrow review of ed6638ea: partial FETCH cancellation

**ACCEPT the partial-FETCH / parked payload-operation cancellation row at the scripted lite-06 request-wrapper seam.** No source repair requested. Keep `mjolnir-rurh.4` open. This is not full feasibility, production carry, pin movement, closure or deployment approval.

Exact target: `ed6638ea3acdbab1a576abad108509a352954c88`. Fresh review sub-agent, no children. Read repository/OpenSpec instructions, full bd prime context, `.4`, prior model-chunk review and finite index. Only review documentation and a bead comment change. Source line references below refer to the independently reconstructed postimage.

## Actual request and cancellation boundary

`lite/publisher.rs:35–198` adds the driver. It parses `moq-lite-06`, asserts equality with Lite06, then supplies Lite06 to the publisher and codecs. This checks the token/version mapping; it does **not** negotiate a connection. PeerSetup is populated directly. The local origin has a real observer-tagged broadcast, track and completed 32-byte frame. A serialized FETCH body is decoded by `RequestServe<FetchServe>`; stream-kind dispatch, remote publisher resolution and real WebTransport SETUP are not run.

`FetchServe::start` calls real `fetch_range` (`3274–3294`), then attaches the group's delegate to the Writer (`3333`). Frame metadata and payload go through the existing serving loop (`3379–3393`, with the streaming alternative at `3418`). The scripted send window accepts ten bytes: two lite-06 header bytes followed by eight 0xF6 payload bytes, then remains pending. The fixture asserts both lengths. This is an injected write window, not QUIC credit; `Log::ack(10)` is an injected acknowledgement, not a QUIC ACK frame or proof of application consumption. A second poll remains pending while Writer settlement observes that prefix (`2100–2105`).

Requester FIN is not replaced with a manual ledger call. `session.close(Close::Fin)` makes the scripted reader return EOF (`lite/test_transport.rs:1007–1015`). In the active Serve state, `RequestServe::poll_serve` calls `poll_requester` (`2025–2035`, `2175–2185`); FetchServe's `GRACEFUL=false` (`3248`) turns that EOF into Cancel. The outer `poll` takes the actual stream and calls `writer.abort` (`2003`), returning Ready(Ok). Precisely, this Serve-state path uses `poll_requester`, not the separate `RequestServe::poll_closed` helper used by Hold/Finish paths.

`Writer::abort` settles and takes/resets the stream (`coding/writer.rs:242–248`). Its consuming Drop releases only unwritten bytes and parks any unresolved written remainder (`582–600`). The fixture then drops the completed request, releasing its retained FetchServe group/payload and working resources; RequestServe Drop settles its owed count (`lite/publisher.rs:2207`). Pull last-drop uses `stats.rs:2116–2119`. Thus completion followed by owner Drop is the operation lifecycle being exercised. The end-of-run assertions observe one same-account true/false pull edge and ops zero for each book. They do not timestamp pull release inside the FIN poll, demonstrate a scheduler wake after FIN (the fixture explicitly polls), or hold/release a relay setup admission slot. These are limits of this seam, not missing replacements for the accepted pull and Writer proofs.

## Accounting and isolation

`Trace` forwards Reserve callbacks to the ledger and records their range, length and flow. The fixture configures transport inputs and reads the book; it does not call release, settlement, refill or pull-release itself. Exact callback vectors require ingress reserve/commit `(0,32)`, egress reserve `(2,32)`, settle `(2,8)`, and one release `(2,24)`. Range 2 is the original payload reservation identity, not a claim that the released tail begins at offset 2. `Delivery::release_unwritten` computes that tail from the written frontier (`stats.rs:3347–3359`): frame end 34 minus frontier 10 equals 24. Already settled bytes cannot be refunded. Remaining written uncertainty would be parked by `park`, not credited back (`3364–3367`); this case ACKs all eight written payload bytes, so no uncertain written bytes remain. It is not a new unacknowledged-prefix experiment, and does not need to duplicate the accepted Writer proof.

Final assertions require committed ingress 32, committed egress 0, settled 8, released 24, debt 0, no park callbacks and ops 0. Conservation is cap 64 = committed 32 + settled 8 + residue 24, with no outstanding amount. The exact single release callback also covers cleanup through abort and subsequent request Drop without duplicate credit.

Owner B uses a separate ledger and subsequently serves four 0xB2 bytes through the same request helper without a window. Exact rows require ingress reserve/commit `(0,4)` and egress reserve/settle `(2,4)`, no release/park, debt 0 and ops 0. This is a positive subsequent independent-book transfer, not concurrent traffic or a fresh verified-auth owner composition test. Existing owner-composition acceptance is preserved.

## Reproduction and provenance

Archived upstream `4a6f522483168ace392718d68b58a402533c897d` from the local cargo git database into a fresh temporary directory. All patch bytes were read from the exact target and matched the working files. The first 26 are byte-identical to `328fc3f7`. Applied all 27 with `patch --batch --fuzz=0`, no offsets, fuzz or rejects. Order:

```text
hook wt-setup fanout refusal datagram-send chunk-remainder canon-scatter
admission-guard report-barrier observer-terminal account-owner lite06-profile
quota-abort pull-slot pull-refusal pull-gate pull-proof resolving-hold
datagram-guard datagram-demand datagram-route-note datagram-route-scale
datagram-route-adopt datagram-route-pending datagram-route-replace model-chunk
partial-fetch
```

Names expand to `spikes/moq-4a6f52248-<name>.patch`. Use `-p1` for hook and from pull-proof onward, `-p0` otherwise. Model-chunk SHA-256: `5fc3079d723fafb77a3e34e5e696eb0ba9d5245e7e0930c862dbc4be8b25413e`. Partial-fetch SHA-256: `9687184fc82b7a6b37ac73363150bc3e0721fead647a7044858d88c16caa3e06`.

The feature additionally enables kio/sim and makes existing scripted/boxed helpers available to hook-spike. The three-line binary calls only partial_fetch_cancel, not hook_spike::run or the six datagram tests. Recipe: `cargo run --offline --features hook-spike -p moq-net --bin partial_fetch`.

Runtime is builder-reported only: Framework, rustc 1.98.1, RUSTUP_TOOLCHAIN unset, one offline cargo job, target `/tmp/moq-hook-target`; 2026-12-01T05:52:24Z–05:52:28Z CARGO_STATUS=0, output `partial-fetch ingress_committed=32 egress_settled=8 egress_released=24 debt=0 other_committed=4 other_settled=4 pull_edges=1`. Earlier failures remain disclosed in partial-fetch.md. This is an assertion-bearing binary run, not a test count. Logs/binary/build inputs were not independently authenticated or rerun. No heavy build, remote runtime, dependency download or real WT setup was performed by this reviewer. Independent verification is exact bytes, clean application and source tracing; documentation passes git diff --check.

## Residuals

Discharge only the partial-FETCH cancellation row at this stated seam. Preserve reachable post-reserve write_frame abort/refund, negotiated verified-owner datagram failure/size accounting with unaffected traffic, Iroh payload weak-abort and remaining finite-profile obligations. Production bounded meter state, debt retention/export and enforcement remain subsequent work. No new exhaustive schedule or duplicate accepted Writer requirement. The source pin and all frozen patches stay unchanged.
