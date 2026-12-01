# Pull slot lifetime on negotiated lite-06

## Marker after relay stream teardown — failed diagnostic

Review `506ff8fb` accepts the datagram-only guard and leaves delivery unproven. This run is that missing assertion. It is not a pass. Guard `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f` was not edited. Successor `moq-4a6f52248-datagram-demand.patch` `c1e2367a905eba41be1f4e6bde32dc6edbbd90d5519700137850f94571778add` arms an inert demand watch and counts three publisher/client events. The fixture `datagram_only_marker_after_relay_stream_teardown` waits until the relay snapshot still lists datagram request id 1 name `tone` and lists no stream, then appends `[0xE1]`.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. Filter `datagram_only_marker_after_relay_stream_teardown`. `CARGO_BEGIN 2026-12-01T03:37:38Z`, `CARGO_END 2026-12-01T03:39:36Z`, `CARGO_STATUS=101`. Finished test in 1m 55s. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-d9f3ff51dccabd1e`. 0 passed; 1 failed; 14 filtered; 2.02s. Slot released `2026-12-01T03:39:36Z`. An earlier same-slot attempt at `2026-12-01T03:31:27Z` was `CARGO_STATUS=patch` and did not run the test.

Panic at `tests/pull_lifetime.rs:1104:18`:

```
marker missing while the datagram request stayed live: recv=Err(Elapsed(())) counts=WireCounts { sent: 1, dropped: 0, unrouted: 0 } snap=DemandSnap { datagrams: [LiveRequest { id: 1, name: "tone" }], streams: [] }
```

Counter boundaries. `sent` increments only after the publisher `send_datagram` returns Ok. That is Quinn or the in-memory transport accepting the body. It is not client recv and not wire delivery. `dropped` increments when the publisher drops an oversize body before send, or when `send_datagram` returns not-ok. A reserve refusal returns `Error::Cancel` and increments neither. `unrouted` increments only when the client `datagram_target` returns None. Decode failure, `Timestamp::new` failure, and `Producer::insert` failure are not counted. The held consumer's `recv` stayed pending, so `[0xE1]` was not inserted into that consumer's state. Which of those uncounted paths rejected it is not in this log.

- demand patch `c1e2367a905eba41be1f4e6bde32dc6edbbd90d5519700137850f94571778add`
- fixture `36e9bf46a4c596d19c55f429587805f874b20c9f6f950abbe0f2340ff4fa6bf0`
- guard unchanged `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`

## Route scale after the early accept

The instrumented rerun is also `CARGO_STATUS=101`. It is not a pass. `CARGO_BEGIN 2026-12-01T03:52:45Z`, `CARGO_END 2026-12-01T03:54:36Z`, rustc 1.98.1, one offline job, existing `/tmp/moq-hook-target`. Filter `datagram_only_marker_after_relay_stream_teardown`. 0 passed; 1 failed; 14 filtered; 2.03s. Slot released `2026-12-01T03:54:37Z`. Guard still `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`.

`[0xD5]` inserted. After the relay stream teardown, `[0xE1]` was decoded and rejected:

```
insert_ok id=1 name=tone arm=legacy token=140575353793880 sequence=0 wire_timestamp=0 info_scale=None route_scale=None payload=[213] raw=[1, 0, 0, 213]
insert    id=1 name=tone arm=legacy token=140575353793880 sequence=1 wire_timestamp=1 info_scale=None route_scale=Some(Timescale::MILLI) payload=[225] raw=[1, 1, 1, 225] error=TimestampMismatch
```

`213` is `0xD5`. `225` is `0xE1`. The raw prefix is subscribe id, sequence, timestamp, payload. The same producer token served both. Sequence and timestamp stepped from 0 to 1. The route arm stayed `legacy`. Nothing recreated the producer.

`sent: 1` is still only the publisher `send_datagram` Ok. This log also shows the client decoded the body. `dropped` and `unrouted` stayed 0 because `TimestampMismatch` is the insert error, which those counters do not observe. The held consumer's `recv` stayed pending because insert did not put the byte in that producer.

The guard accepts the datagram producer scale-less, with route scale `None`, so a datagram can arrive before the stream track answers. When that subscribe later answers, it re-registers the same producer with the stream track's timescale. Lite-06 reports milliseconds for a scale-less track. The producer info stays `None`, so `Producer::push` refuses the millisecond timestamp. `moq-4a6f52248-datagram-route-scale.patch` is the successor: the re-register uses `producer.info().timescale`. The guard file is not edited. The product pin is not edited.

The successor run kept route scale `None` for both datagrams. The same legacy producer inserted sequence 0 payload `0xD5` and sequence 1 payload `0xE1`. `CARGO_BEGIN 2026-12-01T03:59:45Z`, `CARGO_END 2026-12-01T04:00:19Z`, `CARGO_STATUS=0`. 1 passed, 0.09s, 14 filtered. Slot released `2026-12-01T04:00:19Z`. An intermediate run at `03:58:13Z`–`03:58:40Z` inserted `0xE1` and then failed the immediate snapshot after `drop`, before the publisher lease could leave. The fixture now waits up to 2s for tone to leave while `after` stays. That run is this pass.

`sent: 1` on the marker still means the publisher `send_datagram` returned Ok. The passing `recv` is the held consumer. `insert_ok` is the client producer insert. Those are three boundaries. This is the one filtered test, not a full gate, not a pin move, and not acceptance of the remaining rows.

## Answered timescale on the same producer

Review `f2f9601b` accepts the scale-less marker, barrier, cap, and final release, and sends back route-scale for a timed track. `producer.info()` `None` is the provisional registration, not the negotiated scale. A real sequence 0 timestamp 1000 at milliseconds fails if the route stays scale-less. `TimestampMismatch` stays. Timestamps are not rewritten into the sequence. The producer is not replaced, and the held consumer's buffer stays.

Lite-05 and lite-06 `TRACK_INFO` encode a missing timescale as milliseconds. After that answer, a scale-less track and a real millisecond track are the same declaration. A timestamp equal to the sequence stays ambiguous. A timestamp that is not the sequence cannot be a faithful scale-less datagram, because the publisher refuses that pair before send. A non-millisecond scale is distinct on the wire. No new field.

`moq-4a6f52248-datagram-route-adopt.patch` applies `-p1` after the route-scale patch. On the answer it copies the answered timescale and priority onto that same producer (`adopt_info` updates the handle and the shared state) and registers that scale. Provisional `None` lasts only until the answer. Raw numeric wire timestamps are unchanged. `Producer::push` converts when both sides have a scale.

Two earlier same-slot compiles did not run tests. `2026-12-01T04:12:51Z`–`04:12:54Z` was `CARGO_STATUS=127` (`producer` was not mutable). `2026-12-01T04:13:32Z`–`04:13:58Z` was `CARGO_STATUS=127` because the fixture awaited `poll_info`, which takes a `kio::Waiter` and returns `Poll`. The helper now polls `info()`. Early accept already stored provisional `Info::default`, so that call returns at once until the shared timescale becomes the answer.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. Three filters: `datagram_only_marker_after_relay_stream_teardown`, `timed_answer_before_payload_converts_non_milli`, `timed_early_payload_remains_after_answered_scale`. The four accepted guard tests were not repeated. `CARGO_BEGIN 2026-12-01T04:17:44Z`, `CARGO_END 2026-12-01T04:18:17Z`, `CARGO_STATUS=0`. 3 passed, 0.07s, 14 filtered. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-d9f3ff51dccabd1e`. Slot released `2026-12-01T04:18:17Z`. Guard still `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`.

The marker regression printed both inserts on one token `140463416209928`. Sequence 0 payload `[213]` stayed `route_scale None`. Sequence 1 payload `[225]` inserted with `info_scale` and `route_scale` `Timescale::MILLI`. `sent: 1` is still publisher `send_datagram` Ok. `insert_ok` is the client producer. The held `recv` is the consumer boundary. The marker does not claim that `0xE1` stayed unscaled.

`timed_answer_before_payload_converts_non_milli` waits until the held consumer's info timescale is `MICRO`, then appends `Timestamp::new(2_000, MILLI)`. The same consumer reads sequence 0, scale `MICRO`, value `2_000_000`. `timed_early_payload_remains_after_answered_scale` appends `Timestamp::new(0, MICRO)` before that wait, reads payload `[0xC0]` sequence 0 value 0 on that consumer, then after the answer appends the same 2 second millisecond stamp and reads sequence 1, scale `MICRO`, value `2_000_000`. In both, the timestamp value is not the sequence. Not a full gate, not a pin move, and not acceptance of the remaining rows.

- adopt patch `97b19725849ed41735515428bdabf1f0702b8b32da037edb636c6a861bab0162`
- fixture `8945e2cde62d85cf41590e29a7505731b0ee4af73ffbb6c5a71a410d5c6ada7b`
- guard unchanged `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`

## Provisional datagrams wait for the answer

Review `73f537b9` accepts the post-answer conversion and the publisher guard. It sends back a valid early timed datagram. Provisional `None` was decoded as scale-less, so a raw timestamp that was not the sequence became `TimestampMismatch` and was dropped.

`moq-4a6f52248-datagram-route-pending.patch` applies `-p1` after the adopt patch. A provisional route keeps the raw datagram. It does not build an unscaled timestamp. The answer's `register_shared` flushes that queue into the same producer at the answered scale. A confirmed route, including lite-07 scale-less `None`, is not provisional. Lite-05/06 still answers a scale-less track as milliseconds. No new wire field.

A datagram-only subscribe does get `TRACK_INFO`. The publisher's datagram branch answers from the datagram track's info, and lite-05/06 writes milliseconds when that info has no scale. The unknown window is only the client route before that answer is adopted. The subscribe stays until that answer, an error, or cancellation. The queue does not. Its deadline drops the bytes and leaves the subscribe up, so a slow scale-less answer can still deliver a later datagram.

Bounds, matching the 1200-byte datagram cap and the driver's 32-datagram pass: four datagrams or 4800 bytes on one route, and 32 datagrams or 38400 bytes on one session. The datagram that does not fit is dropped. A queued datagram older than two seconds is dropped. Cancellation, route removal, and session end drop what that route still holds. Each of those is `pending_drop` with `route_count`, `route_bytes`, `session_count`, `session_bytes`, `deadline`, or `cancel`. None of them is `TimestampMismatch`.

The test gate holds datagram-only `TRACK_INFO` until `release_metadata_gate`. Unarmed, it is ready. `timed_raw_before_metadata_converts_on_release` sees provisional info, then `pending_hold` for wire timestamp `2_000_000` at sequence 0, with no insert, then after release the same consumer reads sequence 0, scale `MICRO`, value `2_000_000`. `timed_pending_overflow_and_cancel_drop` sees four holds and one `route_count` drop, then four `cancel` drops. `timed_pending_deadline_drops` uses a 200ms deadline and does not deliver that datagram after release. The answer-first MICRO conversion and the scale-less marker stay in the same job. The marker's first datagram was `pending_hold` then `insert_ok` at `Timescale::MILLI` on the same token; `0xE1` inserted at milliseconds. `sent` is still publisher `send_datagram` Ok.

An earlier compile `2026-12-01T04:35:08Z`–`04:35:12Z` was `CARGO_STATUS=101` (`expire_pending` borrowed the queue twice). The next run `04:35:54Z`–`04:37:57Z` passed four tests and failed the overflow assertion because it required the last appended timestamp to be the one dropped. The datagram that did not fit was sequence 0. The assertion now counts four holds and one `route_count` drop.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. Five filters. The four accepted guard tests were not repeated. `CARGO_BEGIN 2026-12-01T04:38:34Z`, `CARGO_END 2026-12-01T04:39:07Z`, `CARGO_STATUS=0`. 5 passed, 0.72s, 14 filtered. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-d9f3ff51dccabd1e`. Slot released `2026-12-01T04:39:07Z`. Guard still `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`. Not a full gate and not a pin move.

- pending patch `e6586bbcb44350caa0713b0c75aa1423660bf48e5c218d628f8296d6e07dd643`
- fixture `78cfc19ff50132167f032287e5c247a046a54c25effd2d81dc58e1b30e661f71`
- guard unchanged `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`

## Replacing a route releases the old queue

Review `0924b776` accepts the early MICRO delivery and sends back route replacement. `moq-4a6f52248-datagram-route-replace.patch` applies `-p1` after the pending patch. Both legacy inserts, `register_shared` and `SharedDatagrams::new`, go through one install. A different producer at that name releases the displaced token's raw queue once (`replace`). The same producer is flushed, not discarded. Cancelling or ending a producer always releases that producer's own queue, and removes the name only when that producer still owns it.

The session ceiling stays 32 datagrams. `replaced_route_releases_its_queue_and_keeps_the_new_one` fills it, drops one more, then installs a new producer on a full route. The old token's four datagrams leave the counters at once. The new route still holds four after the old producer is released. A same-producer confirmed install flushes its own queue. No deadline wait. The fixture calls that function on the patched library. `moq-net`'s own `cfg(test)` harness does not build in this workspace (`AbortSlot::fire` in `stats.rs`), so this job does not compile it.

`timed_pending_deadline_drops` still waits for `pending_drop` / `deadline` before the answer, which is the armed session clock. After release it requires the same consumer's timescale to become `MICRO` and requires a later payload `0xC6` at wire `3_000_000`. The expired `0xC5` payload is not that datagram. A closed subscribe is not a pass.

Pending patch and guard bytes stay as reviewed. Not a full gate and not a pin move.

The first Framework attempt `2026-12-01T04:55:51Z`–`04:56:29Z` compiled the five queue tests (`TEST_STATUS=0`) and did not compile the replacement proof: `cargo test -p moq-net --lib` from the relay workspace returned `LIB_STATUS=101` because `moq-net` is not a workspace member. The next attempt `04:56:52Z`–`04:57:21Z` compiled that library from `/tmp/moq-admit` and stopped on `stats.rs` `AbortSlot::fire` under `cfg(test)`. The proof then moved into the library the relay already builds. `04:59:38Z`–`04:59:40Z` was `CARGO_STATUS=101` because that body used `time::sim`, `Info::produce`, and `GoingAway::default`, which exist only under `cfg(test)`. A patch built from the local tree missed `pull-proof` context in `datagram.rs` and `lib.rs` and was `PATCH_FAIL`. The proof now uses `Deadlines::new`, `datagram::standalone`, and `goaway::Handle::new`.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. Six filters. `CARGO_BEGIN 2026-12-01T05:03:06Z`, `CARGO_END 2026-12-01T05:06:48Z`, `CARGO_STATUS=0`. 6 passed, 0.31s, 14 filtered. Slot released `2026-12-01T05:06:48Z`. Guard still `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`. Pending patch still `e6586bbcb44350caa0713b0c75aa1423660bf48e5c218d628f8296d6e07dd643`.

- replace patch `2e6b2260e6955f3a02b1e18f8f7b44644d5cea2f96a01187746cd06b20145f5e`
- fixture `39c504ce037d2bfc1e0b12579e8667eb9c8f4ddfedfe13642cad4761a5e982c3`

## Datagram-only SubscribeServe guard

Review `ce43705e` accepts the held-query gap in `01bb4b09`. This successor is the R3 guard. `moq-4a6f52248-datagram-guard.patch` applies `-p1` after the frozen resolving-hold patch. `SubscribeServe::datagrams` is the one constructor for the Pending and NotFound fallbacks. It calls `admit_pull` before `poll_info`, `poll_recv`, or `DatagramSend`. `Refused` returns `Error::Unauthorized` and does not build the state. `Held` stays in the state until that request drops. A combined stream subscription still uses `LegacyDatagrams` and does not take a second pull. `HeldDatagrams` is not admitted.

The datagram track is published on the relay origin, so the serving broadcast is local and the subscribe selects that branch. The lite-06 client registers the datagram producer when the subscribe id is allocated. A datagram-only publisher never resolves the stream track, and an unregistered id is dropped. This is not a `SharedDatagrams` timeout.

Below the cap, payload `[0xD2]` arrives, `begins` stays 1, and drop releases once. At the cap, the owner's datagram recv is terminal Unauthorized, `begins` stays 1, and the other owner receives `[0xD4]`. On one session, the datagram demand and a later stream subscribe share one begin. The stream frame is `[0xA1]`. Dropping the stream leaves `edges == [true]`, `ends == 0`, and `held == 1`. Dropping the datagram demand releases once. The same-name stream subscription still counts once, and its passive datagram consumer adds no edge.

A datagram appended after that stream subscribe did not arrive. The client recv stayed pending for 8 seconds while the slot stayed held. That payload is not claimed. Relayed datagram-only lookup is not this row: the relay broadcast is not local, so this branch does not serve those bytes.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1 on the driver PATH, `CARGO_BUILD_JOBS=1`, `--offline`. Filter `datagram`. `CARGO_BEGIN 2026-12-01T03:11:37Z`, `CARGO_END 2026-12-01T03:12:09Z`, `CARGO_STATUS=0`. Four passed, 2.15s, ten filtered. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-d9f3ff51dccabd1e`. Slot released `2026-12-01T03:12:09Z`. Not a full gate. Fresh review is still owed.

- `moq-4a6f52248-datagram-guard.patch` `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`
- `pull-lifetime.rs` `69a44145439133b6349860734de1775469730d9212963bc1405415c0e434b760`
- resolving-hold unchanged `389c294220c1b9cba3fbe2dbbfe9790d5a6323cc5c1a55f8dc978e35674bb603`
- pull-proof unchanged `e069c4cc804557a13df624b7a5b39d15dfbccaa8c3dc0b830f2719e185698f6b`
- pull-gate unchanged `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8`
- quota-abort unchanged `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904`

## Relay hold after review ca725278

Review `ca725278` accepts the other R1/R2 limits of `e069c4cc` and sends back only the client Pending schedule. This successor does not change admission. `moq-4a6f52248-resolving-hold.patch` applies `-p1` after the frozen pull-proof patch. Feature `resolving-hold` is scratch-only. When armed, the matching `Resolving::poll_ok` on that session returns Pending and keeps the waker. The test waits on that relay arrival, refuses the other request on the same session, checks the query is still held, then releases it. The red arm bumps a test-only generation and the released query is Unauthorized. The fixed arm returns Ok and the same session reads `[0x71]`. No sleep orders the steps. One slot, and drop or disarm clears it. The production gate is unchanged when the feature is off.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. Test `same_refused_session_pending_info_then_succeeds`. `CARGO_BEGIN 2026-12-01T01:35:19Z`, `CARGO_END 2026-12-01T01:37:55Z`, `CARGO_STATUS=0`. One passed, 0.92s, ten filtered. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-d9f3ff51dccabd1e`. Slot released `2026-12-01T01:37:55Z`. An earlier same-slot compile at `01:34:53Z` failed because `gen` is reserved (`CARGO_STATUS=101`). Not a full gate. Datagram-only `SubscribeServe` is still next. Fresh review of this barrier is still owed.

- `moq-4a6f52248-resolving-hold.patch` `389c294220c1b9cba3fbe2dbbfe9790d5a6323cc5c1a55f8dc978e35674bb603`
- `pull-lifetime.rs` `8dafa02b649540ada8303eb2730b868164be09c915b4b3e5c45f6265fdb3a54c`
- pull-proof unchanged `e069c4cc804557a13df624b7a5b39d15dfbccaa8c3dc0b830f2719e185698f6b`
- pull-gate unchanged `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8`

## Proof successor after review d9272628

Review `d9272628` supports the `ba55a5e9` source repair and sends back only the proof claims. This successor does not change admission. `moq-4a6f52248-pull-proof.patch` applies `-p1` after the frozen pull-gate patch. It adds probe waits inside `session_pull(true)` and `session_pull(false)`, a refused-first case, callback re-entry poison, and `track_serve_outcome`. `TrackServeRun` uses that function for the same three arms. There is no production await. The hand-set `began` probe is removed. A hand-set flag is not a begin.

`finish` and last release run the callbacks on the calling thread before they publish Held or Idle. Nothing in that path awaits, so a cancellation poll cannot land between the callbacks.

The wire can still deliver TRACK_INFO before a fast reset, because that reply is its own stream. That is info-first, measured separately. Refusal-before-info is the one-poll arm: both ready, and the error wins. The same refused session polls an unrelated info query Pending, then that same query returns Ok. Four finished refusals on four names match `denied == 4`, with no waiter and no extra begin. Re-entry poisons and does not compensate. A panicking begin, before the book mutex, closes that reader session with Cancel, ends nothing, leaves the publisher up, and a new session admits.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. `CARGO_BEGIN 2026-12-01T01:16:55Z`, `CARGO_END 2026-12-01T01:17:43Z`, `CARGO_STATUS=0`. Eleven tests passed, 22.04s. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-c28f416055df261c`. Slot released `2026-12-01T01:17:44Z`. Not a full gate. The datagram-only `SubscribeServe` guard is still next. Fresh review of this successor is still owed.

- `moq-4a6f52248-pull-proof.patch` `e069c4cc804557a13df624b7a5b39d15dfbccaa8c3dc0b830f2719e185698f6b`
- `pull-lifetime.rs` `805800d3ad4f5dff63d8c8df9d9c50f136f0527c57928aa77b14048d293acf77`
- pull-gate unchanged `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8`
- pull-slot unchanged `f03bbb409d9dcb9f349cd1edf82ac4889adaf4094f2026c891641175dd287aad`
- historical refusal unchanged `9efab9724abe3e8182ab10ec64bf231c59843988fd2373d0117a3cd31ad1c97d`

## Parent option 1 supersedes the wire-change stop

Assessment `85245099` option 1 is the parent decision. Advise `dec7a588` accepted the R2 machine in `bc0a07e1`. The successor is `moq-4a6f52248-pull-gate.patch`, applied `-p0` after the frozen pull-slot patch and the historical refusal patch. It removes `subscribe_refused_gen` from the active tree. `PullGate` is Idle, Admitting, Held(n), Releasing, then Poison. Admitting stays through `begin_pull` true and `session_pull(true)`. A false begin returns to Idle with no end and no edge. Contention during Admitting or Releasing is an immediate refusal, with no waiter. Callbacks run outside the gate mutex. A panicking callback poisons the gate, fires the session abort once, and does not publish Idle. A local Subscriber is not admission. The request is terminal `Unauthorized` before a new group. Same-name joins share the held slot. Another owner is separate. An explicit retry after the last drop reads a new frame. `pull_gate_probes` is the same-gate barrier for two first operations, last release against a new begin, provisional rollback, and poison. The distinct-session ticket race is book capacity, not that barrier. Datagram-only `SubscribeServe` is still unguarded. This run does not claim that path is metered.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. `CARGO_BEGIN 2026-12-01T00:35:23Z`, `CARGO_END 2026-12-01T00:36:02Z`, `CARGO_STATUS=0`. Seven tests passed, 11.71s. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-c28f416055df261c`. Slot released. Not a full gate. Fresh review of this increment is still owed.

- `moq-4a6f52248-pull-gate.patch` `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8`
- `pull-lifetime.rs` `b497dec2a76ab794765e403429a02c6233a28dd1b3a71a19cdff3c081a382159`
- pull-slot unchanged `f03bbb409d9dcb9f349cd1edf82ac4889adaf4094f2026c891641175dd287aad`
- historical refusal patch unchanged `9efab9724abe3e8182ab10ec64bf231c59843988fd2373d0117a3cd31ad1c97d`
- quota-abort unchanged `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904`

The paragraphs below are history, including the withdrawn wire-change stop and the sent-back generation patch. They are not the current gate.

The paragraphs below through "Choice, not built" are the withdrawn `cf6dfc58` stop. They are not the current decision.

## Stop after review 0d01c54c (R1 needs a wire choice)

Review commit `0d01c54c` (`reviews/review4c2bcff2.md`) sends `4c2bcff2` back. R1 and R2 are genuine. No successor patch was built. No Framework job ran. `subscribe_refused_gen` stays only inside the sent-back patch `9efab972…`. Another session-wide counter will not be added. Frozen pull-slot, quota-abort, fetch-Unauthorized, and weak-abort bytes stay as they are. At that commit, `design.md` and `specs/relay-metering/spec.md` had not yet been amended.

R1 cannot be repaired inside this pin's lite-06 messages. `lite::Track` is `{broadcast, instance, node, track}` and is documented as one info reply reused across every SUBSCRIBE and FETCH. `Subscribe.id` exists only on SUBSCRIBE. Lite-05+ writes no SUBSCRIBE_OK: `Establish::poll` returns success as soon as the SUBSCRIBE bytes are flushed (`subscriber.rs` `has_track_stream` arm), and `Pipelined::poll` then stays `Pending` for the life of a healthy stream. `TrackServeRun` resolves the subscriber when TRACK_INFO is `Ready` while that pipelined poll is still `Pending` (`subscriber.rs` 11569–11612). A refusal is a later reset of a different stream. A generation check after `poll_info` already returned cannot recall that reply. Holding every TRACK_INFO until some same-name SUBSCRIBE arrives would stall a standalone info query, which this stream is specified to serve without subscribing. That pairing is the repair, and it is a wire change.

**Choice, not built:** put the existing `Subscribe.id` on the Track request that belongs to that one attempt. The server keeps an attempt object keyed by that id. It writes TRACK_INFO success only after `begin_pull` for that id returns true. On false it resets the SUBSCRIBE stream and the Track stream with `StreamError::Unauthorized` (`0x3b`) and writes no TRACK_INFO success. The client resolves `known` only for that id, after the Track reply and the subscribe outcome agree. A Track request with no id stays info-only and is not a pull, so an unrelated pending query is not poisoned and a later same-name subscribe can be admitted after the slot drops. Same-name coalesced demand shares one attempt id only when it is one wire SUBSCRIBE. This encoding is incompatible with an unpatched lite-06 peer. It needs a new moq pin, not another overlay on `4a6f52248`.

R2 does not need a new message and was not coded in this stop. The same-session machine, when R1's pin exists, is a dedicated pull gate (not the model lock): `Idle`, `Admitting`, `Held(n)`, `Releasing`. `0→1` publishes `Held` only after `begin_pull` returns true, then `session_pull(true)`. A second op during `Admitting` waits or fails closed and does not receive a `Pull`. A false callback rolls the pending admitter back to `Idle` with checked arithmetic and does not `store(0)` over a joined op. `1→0` runs `end_pull` then `session_pull(false)` before a new begin observes `Idle`. The gate is not held across the quota callback. Re-entry from a callback fails closed. Proof is a deterministic same-session two-first-op schedule and a last-drop/new-begin schedule. The existing distinct-session ticket race does not establish this.

R3 stays next and was not implemented. Approved clarification, recorded here only: a pull is one relay session with any admitted active wire SUBSCRIBE or in-flight FETCH. A lite-06 SUBSCRIBE carrying same-name groups and datagrams counts once. A passive local consumer or cached handle without active wire demand does not extend that lifetime. An independently active datagram subscription must hold that session's pull until it ends. Publisher `SubscribeServe::Datagrams` (`lite/publisher.rs` around 2520) still answers a genuine datagram-only SUBSCRIBE without `admit_pull`. That requirement stays. The sections below are the `4c2bcff2` and `a82c522` records.

Successor of review `d3baa693`, which accepts `e1fee97a` as the WebTransport payload-quota abort of one reader session. This row is the residual pull lifetime: one session slot for a subscribe plus an in-flight fetch, datagram lifetime against the same-name stream subscription, and one ticket-ordered shared-owner race. It is not a production change and not a full gate. Pin `4a6f52248` is unchanged. The quota-abort patch `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904` and every earlier permit, hook, and quota patch stay byte-identical.

## Terminal subscribe refusal

`a82c522` is not this claim. Its green run aborted the refused racer after `begin_pull` returned false. Resuming that task retried `Error::Cancel` and exposed a subscriber with no new `take`.

`moq-4a6f52248-pull-refusal.patch` applies after the frozen pull-slot patch. `Subscribing::poll_ok` returns `Error::Unauthorized` on `PullAdmit::Refused` and bumps `Session::subscribe_refused_gen`. `Error::Cancel` and `Error::Stream(StreamError::Cancel)` are `Retry::Same`. `Error::Unauthorized` and `Error::Stream(StreamError::Unauthorized)` are `Retry::Never`. `StreamError::from(&Error::Unauthorized)` is `StreamError::Unauthorized` (`0x3b`). `RequestServe::poll` resets that stream and returns `Ok`, so the session stays up. That is not `SessionError::Unauthorized` (`0x2`) and not the payload-quota `Session::abort(Error::Cancel)`.

Lite-06 treats `TRACK_INFO` as acceptance. A `Resolving` records `subscribe_refused_gen` when it is opened. If the generation moved, `Resolving::poll_ok` returns `Error::Unauthorized` and does not hand back info. A query opened after the bump is a new attempt. The same session, once the holder drops and the slot releases, subscribes again and reads a frame.

The race grants both parked begins, then awaits the refused `JoinHandle`. It requires a terminal `Unauthorized` string (no `Cancel`, no `Session`), no exposed subscriber, and `begins == 1`. It does not abort the task and does not stop at the first `poll`. End-then-begin and begin-then-end on the same owner still run. `begin_pull`'s ticket wait is the condvar itself. `end_pull` still uses `block_in_place`.

`design.md` and `specs/relay-metering/spec.md` still say a datagram subscription counts as a pull. This fixture measured the opposite and those files were not edited. A datagram consumer alone is not the session slot. Fresh review of this increment has to cover that discrepancy.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`. `CARGO_BEGIN 2026-11-30T23:30:03Z`, `CARGO_END 2026-11-30T23:32:20Z`, `CARGO_STATUS=0`. Four tests passed, 2.75s. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-c28f416055df261c` (incremental; the hash is not a new artifact id). Slot released with `CARGO_STATUS=0`. Scratch trees removed. `/tmp/moq-hook-target` kept. Not a full gate.

- `moq-4a6f52248-pull-refusal.patch` `9efab9724abe3e8182ab10ec64bf231c59843988fd2373d0117a3cd31ad1c97d`
- `pull-lifetime.rs` `dfe349876c3cfdca75d1cadec7701e996458e4a291edecb13c8a600e2c72b1a2`
- `moq-4a6f52248-pull-slot.patch` unchanged `f03bbb409d9dcb9f349cd1edf82ac4889adaf4094f2026c891641175dd287aad`
- quota-abort unchanged `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904`

The sections below are the `a82c522` record, including the `Error::Cancel` refusal and the aborted racer.

`begin_pull` receives only the account. Before this successor, every operation called it, so a fetch on a session that already held the slot looked like a second session. `moq-4a6f52248-pull-slot.patch` calls `begin_pull` / `end_pull` only on the session `pull_ops` 0↔1 edge. A second operation on that session increments the counter and does not ask the book again. `session_pull` stays on that same edge. The compare-exchange failure path stores `0` if `begin_pull` returns false. That store is not safe against a second `poll` that has already incremented the same session. This fixture does not race two first operations on one session.

## What the fixture drives

One flag-on WebTransport relay, moq-lite-06 only, `set_lite06_only(true)` before `Relay::load`. Verified owners use the accepted full 32-byte `OwnerTable`. The book caps each owner at one session slot and issues a permit for every payload reserve. It is not a payload-quota book.

Coalesced subscribe and in-flight fetch on one session: one `begin_pull`, one true edge. The other owner, on its own broadcast, is admitted while that slot is held. A second session of the full owner is refused with `Error::Cancel` before `subscribe` returns a subscriber. The fetch does not add a begin. One `poll` of the unfinished group stays `Pending`, so the fetch pull is still held. Dropping the subscribe first does not end owner A's slot. Dropping the fetch first does not either. The last drop in each order is the single `end_pull` for that owner. A later group is not opened on the in-flight fetch.

Datagrams on this pin do not take a relay `Pull`. `admit_pull` runs for the stream `SUBSCRIBE` (`Subscribing::poll_ok`) and for a fetch. After that stream subscribe, `datagrams(name).info()` and `recv` add no begin and no edge. Dropping the stream `Subscriber` releases the session slot while the datagram consumer is still held. A two-second `recv` after that does not deliver. A new session subscribe of the same owner is then admitted. Dropping the datagram consumer adds no edge. `design.md` and `specs/relay-metering/spec.md` still say a datagram subscription counts as a pull. Those files were not edited. This run does not claim queue drop, `FrameTooLarge`, reader rejection, or a second datagram take.

The shared-owner race parks `begin_pull` and `end_pull` on a condvar ticket. The test grants one ticket at a time. Sleeps are not the order. The two first sessions use different broadcast names. While both begins are parked, neither client has a subscriber. Granting the lower ticket admits one session. Granting the other sees `held == 1` and returns false, and that client's exposed flag is still false. The refused task is then aborted. Granting the end ticket before the next begin admits the waiter. Granting a begin while the slot is held adds no edge, and the following end releases it. The owner's edges are `[true, false, true, false]` and its end count is 2.

An earlier run polled the refused `JoinHandle` for 400ms after `begin_pull` had already returned false (`decisions [(1, 1, 0, true), (2, 1, 1, false)]`). That poll let the client keep running, and the exposed flag became true with no further successful `take`. This client retries `Error::Cancel`. That later subscriber is not an admitted slot. The green run does not treat it as success and does not claim it is closed. Same-name fanout of two subscribers, payload-model branches, live datagram transport composition, and Iroh abort stay open. The quota patch does not arm Iroh. Accepted fetch `Unauthorized` and the same-open-group drop tests were not rerun.

## Run

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1 first on `PATH`, `unset RUSTUP_TOOLCHAIN`, `CARGO_BUILD_JOBS=1`, `--offline`, `--test-threads=1`.

`CARGO_BEGIN 2026-11-30T22:53:00Z`, `CARGO_END 2026-11-30T22:53:31Z`, `CARGO_STATUS=0`. Three tests passed, 2.44s. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-c28f416055df261c`. Slot released with `CARGO_STATUS=0`. Scratch trees removed. `/tmp/moq-hook-target` kept.

```
cargo test --offline --test pull_lifetime -- --test-threads=1 --nocapture
```

The driver applies the frozen series through `moq-4a6f52248-quota-abort.patch` `-p0`, then `moq-4a6f52248-pull-slot.patch` `-p0`, the unchanged product observe, account-export, and lite-06 Iroh patches, and copies `pull-lifetime.rs` to `tests/pull_lifetime.rs`. Scratch `Cargo.toml` adds `spike-fixture` and `[patch]` onto `/tmp/moq-admit/rs/*`. No `hook-spike`. Committed `native/mjolnir_relay/Cargo.toml` is not edited.

## Artifacts

- `moq-4a6f52248-pull-slot.patch` `f03bbb409d9dcb9f349cd1edf82ac4889adaf4094f2026c891641175dd287aad`
- `pull-lifetime.rs` `b5d9561185778010ab06a771b3fef9924355aee5c7525eeaff268ea8cb5bb4cc`

Not a full gate.
