# Fresh review of 7d5ec93e: provisional datagram queue

**Verdict: SEND-BACK replacement cleanup and recovery proof; accept the narrow early MICRO delivery repair.** Preserve the prior post-answer conversion, publisher guard, R1/R2 and local-origin E1 acceptance. This is not approval of complete R3, the full meter, or a product pin move.

Reader: fresh Codex review session, explicitly assigned as the review sub-agent. Exact target `7d5ec93eceae4ce0021989ff419a0224b756719b`; prior `73f537b9` / `review296f61b5.md`. Only this review and a comment on open `mjolnir-rurh.4` are changed. No source, task checkboxes, closure, deployment, subagents, heavy build or remote runtime. Upstream line references below refer to the independently reconstructed tree after all 24 overlays.

## R1 — displaced pending queues survive route replacement

Medium, `lite/subscriber.rs:3124–3146`, `891–906`, and `11594–11605`: `register_shared` and `SharedDatagrams::new` insert into the `(path, name)` map without handling the displaced entry. A different producer B replacing provisional A therefore leaves A's raw queue and count/bytes charged. Later `unregister_shared(A)` and shared-end cleanup drop A's pending bytes only if the current entry is still A; when B owns the name, they skip that cleanup. The existing identity guard correctly protects B's routing entry, but must not prevent releasing A's independent queue.

Concrete state transition: hold four bodies under token A; install B at the same path/name (for example overlapping old/new source lifetimes); cancel/end A. The map correctly retains B, but `pending.by_token[A]`, its count and its bytes remain until expiry/session destruction. This violates the claimed replacement/cancellation release and can deny other provisional routes capacity during the deadline window. Pending keys are state addresses (`model/datagram.rs:455–457`) and the pending queue retains only raw bytes and arrival times, not ownership of the state. If A's last handles disappear, address reuse is an additional stale-token risk: a newly allocated producer with that address can take the old queue. That reuse is a source-level hazard, not a claimed runtime reproduction or guaranteed allocator outcome.

Handle displaced entries explicitly, releasing the old token only when it is a different producer. Always clear a cancelling producer's own queue even if another producer now owns its name; keep the map identity guard. Keep same-producer provisional-to-confirmed registration intact so its queue is flushed rather than discarded. Cover both insertion sites, and prove old cancellation cannot delete B or charge/drop B's entries. A generation/owned identity is an alternative to raw-address identity, but does not excuse missing release.

## R2 — prove positive recovery and released capacity

Medium, `spikes/pull-lifetime.rs:1412–1455`: the deadline test genuinely observes a hold, waits for `pending_drop/deadline` before releasing metadata, and sends no intervening payload. That is useful active-expiry evidence, not merely expiry on the next arrival. But its final assertion explicitly accepts `Ok(Err(_))` and `Ok(Ok(None))`. A permanently dead subscription passes. It never waits for the late answered scale or sends/receives a later payload, so it does not establish the documented recovery contract.

After expiry, release the answer, observe MICRO on the same held consumer, and deliver a distinct later timestamp/payload within a bounded wait. Permit UDP loss using bounded retries or a deterministic transport control; do not require every packet. Assert the expired marker never returns. Also prove the session budget can be reused after flush, expiry, cancellation and replacement, with no cross-token delivery. The five reported tests cover a single route at a time; they do not exercise the 32-entry session ceiling or exact byte/count restoration. A small deterministic queue/route test can cover these without a full meter gate. The byte ceilings follow from the 1200-byte cap times the count bounds, so separately forcing unreachable byte-only overflow branches is unnecessary.

The overflow assertion revision is valid: four observed holds plus one explicit route-count drop cannot pass when every packet is lost, and UDP arrival order need not match append order. Cancellation then requires four explicit drops. Do not restore the incorrect assertion that the last appended timestamp must be dropped. Those observations alone still cannot detect leaked counters or prove subsequent useful service.

## What this successor establishes

`provisional` now distinguishes unknown metadata from confirmed scale-less metadata. A known provisional route queues the raw body before Timestamp construction. The answer adopts info onto the existing producer and flushes its queue using the answered timescale. No channel, consumer cursor, sequence state or buffered history is replaced; no provisional unscaled zero is inserted anymore. Confirmed None remains a valid separate state. Lite-05/06 None-as-MILLI ambiguity remains documented and unchanged.

The new publisher gate at `lite/publisher.rs:2128` blocks the actual TRACK_INFO write, after reading publisher info. `timed_raw_before_metadata_converts_on_release` observes provisional info and `pending_hold` for sequence 0/raw 2,000,000 with no successful insert before release, then checks the same consumer's payload, sequence, MICRO scale and value. This repairs the previous zero/equal-sequence non-proof. The answer-first test still checks MILLI 2000 converted through a MICRO track to 2,000,000. The E1 teardown control is retained. There is no dedicated deterministic same-driver-pass regression or multiple-reader history assertion; source serialization supports the transition but do not describe those as separately tested.

Queue admissions check route count/bytes and session count/bytes before HashMap entry creation or VecDeque growth (`subscriber.rs:917–950`). Limits are 4/4800 and 32/38400. `take_pending` removes the queue once and releases each body's length/count before flush/drop; expiry removes expired bodies and releases the same quantities. Saturating subtraction does not by itself prove accounting correctness, hence the capacity-reuse control above. Queue entries contain bounded raw bodies; decoding and diagnostic prefix/name/scale allocations occur before admission, so this is not a literal allocation-free rejection path. Prefixes are capped at 24/8 bytes and route-note retention at 64; no payload-sized allocation bypass of the pending budget was found. Diagnostic allocation on rejected packets remains a scratch instrumentation cost.

The default deadline is two seconds. `DatagramRecv` calls expiry and arms/polls `kio::clock::Deadline` (`subscriber.rs:2209–2215`), whose clock queue registers an actual wake (`kio/src/clock/deadline.rs:306–355`). This is an active timer, not solely arrival-driven pruning. Driver passes bracket source polling; newly registered provisional routes wake the driver. Ordinary expiry drops only queued bytes, leaving the subscribe state intact by source inspection. Expiry and cancellation are explicit pending-drop notes, not TimestampMismatch. Session destruction drops the remaining pending map. R1 limits the stronger claim that every route replacement/cancellation immediately releases its own bytes.

## Verification and scope

Independently archived local Cargo Git revision `4a6f522483168ace392718d68b58a402533c897d` into a fresh temporary tree and applied all 24 overlays with `patch --batch --fuzz=0`, with no rejects. Same 23-overlay order as the previous review, followed by datagram-route-pending with `-p1`. No original checkout or source was modified. `git diff --check` passes.

Verified SHA-256:

- pending: `e6586bbcb44350caa0713b0c75aa1423660bf48e5c218d628f8296d6e07dd643`;
- fixture: `78cfc19ff50132167f032287e5c247a046a54c25effd2d81dc58e1b30e661f71`;
- accepted guard, unchanged: `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`.

Framework's five passes, 0.72s, 14 filtered, CARGO_STATUS=0 at 2026-12-01T04:38:34Z–04:39:07Z remain builder-reported, not independently rerun. This review used clean application and source/test inspection only. Carry R1/R2 above on existing open `mjolnir-rurh.4`; no repeat publisher-guard run or full metering/pin approval is requested.
