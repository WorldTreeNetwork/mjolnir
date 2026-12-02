# Pull lifetime after `4319c53e`

Proposal for a fresh review. No product change. Not compiled. Packaging holds the Framework slot, so this fixture has not been run. `4319c53e` is a terminal log, not a full gate, and not an acceptance of the reverse-order assert that log happened to pass.

## What the log actually showed

`fetch_refusal_exposes_nothing_and_last_pull_drops` exited 0 in 0.88s (`CARGO_STATUS=0`, patch `30bccd69fd22fe0d52cceda5152b9be8e07764462ba0b05bf786d0042f0984ac`). On `live-b` the new account was `[true]` while both client handles were in scope. After the subscribe was dropped, and after a 200ms sleep, that account was `[true, false]`. Dropping the client fetch afterwards added no edge.

That assert was written to match the log. It is withdrawn. `[true]` at the overlap only means the session count was 1. It does not mean both relay pulls were still held.

## Two different objects

The book records `session_pull` on the relay session (`Pull::begin` / `Drop for Pull` in `stats.rs`). The 0↔1 edges are the only edges. A second operation on the same session adds no edge. The last `Pull` to drop emits `(account, false)`.

The test's `fetched` value is the client's decoded `group::Consumer`. It is not the relay `Pull`.

Relay fetch admission stores `Arc<Pull>` on `Fetching` (`track.rs`, "Held until this fetch and every meter it handed out are dropped"). `poll_answer` clones that arc onto the group meter with `Meter::with_pull`. `FetchServe` (`lite/publisher.rs`) then `writer.bill(group.delegate())`. `Meter::delegate` clones `MeterTail`, and `MeterTail.pull` is the arc that keeps the guard. The comment on `FetchServe` is "Answers a FETCH stream: a single cached group, streamed in order." When `poll_read_objects` returns `Ready(Ok(0))` or `poll_next_frame` returns `None`, the serve writes the group end and returns `ControlFlow::Break`. That drops the serve task, the billed meter, and the `Pull`.

`group::Consumer::poll_frame_source` calls `poll_terminal` when the next frame is not committed. `Outcome::Open` returns `Pending`. `Outcome::Finished` returns ready, and the serve then ends. An open producer group is specified to park the relay fetch and keep the `Pull`. A finished or capped group ends the relay fetch even if the client still holds the decoded consumer.

`FetchServe::GRACEFUL` is false. A requester FIN aborts the reply and drops the same guard. Holding the client handle is what keeps that FIN from happening. It does not, by itself, keep a serve that has already broken.

## Which one `4319c53e` was

The `live-b` producer wrote one frame and had not called `finish`. The client read that frame and stopped. It did not poll a second frame. The end edge was sampled only after the subscribe was dropped and the task slept 200ms.

That sample cannot separate the two cases:

- The relay serve had already left `Pending` after copying the one cached frame, while the subscribe still held the session. Overlap stays `[true]` because the fetch's release is not a 0↔1 edge. The subscribe drop is then the last `Pull`, so the book becomes `[true, false]` while the client fetch handle is still in scope. That is a completed cached serve, not an outstanding transport pull. The client handle outliving it is what `MeterTail` and `FetchServe` specify.
- Or the serve was still parked, and the guard was retired while that park was live. The log does not show a pending second read, so it does not prove this.

The supported reading of the accepted session rule (`design.md`, "Session reservation") is the first one: the last **operation** to end decrements. The operation is the relay `Pull` held by the subscribe guard or by the in-flight `FetchServe` meter. It is not the client's cached group handle, and it is not "a fetch that once existed."

## Fixture now prepared

`moq-4a6f52248-refusal.patch` hash `a2e31ad85910e5b87f08827951fbf706fd8715cc7caf96d37e5aa2a64df53faf`. Hook patch hash stays `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852`. Not run.

`live` is unchanged: a completed fetch dropped while a read subscribe is held stays `[true]`; the subscribe drop is `[true, false]` before the session drops.

`live-b` and `live-d` each write frame 0 of an unfinished group 0, read that frame, and pin `read_frame` for frame 1. `holds_open` requires that poll to stay pending for 200ms before the overlap assert and again immediately before the first drop's edge assert. The subscribe is a real read of finished group 1. Each broadcast has its own account. The session and the subscriber origin stay alive until that account is `[true, false]`.

- `live-b`: drop the subscribe first. The account must stay `[true]` while the second fetch read is still pending. Dropping that pending read is the `[true, false]` edge.
- `live-d`: drop the pending fetch first. The account must stay `[true]` while the subscribe is held. The subscribe drop is the `[true, false]` edge.

`live-c` is unchanged: refused fetch is `Unauthorized`, no new edge, then the same session fetches successfully.

If `live-b` fails because the subscribe drop emits `false` while the second read is still pending, that is early retirement of the relay guard. The assert is not to be edited to expect `[true, false]` on that drop. That failure would be a spike defect against the lifecycle above, or a reason to send this proposal back. It is not a reason to match `4319c53e`.

## Amendment offered for review

Add this sentence to the session-reservation paragraph, and do not treat it as accepted until a fresh review says so:

> A pull ends when its relay `Pull` drops: the confirmed subscribe guard, or the `FetchServe` meter that holds the fetch. A client `group::Consumer` left after that serve has broken is a cached handle and is not a pull. An unfinished producer group (`Outcome::Open`) keeps the serve parked in `poll_next_frame` and keeps the pull until the group ends or the fetch stream drops.

No other matrix row moves. Mint and Iroh stay at `3cf09e91171880528a06fd3836a34c7b67bd509c`.

## Framework run of `2e8d3536`

Slot taken `2026-11-29T16:06Z`, released `2026-11-29T16:16Z`. Tree `/tmp/moq-refusal-2e8d` was a `git archive` of `4a6f522483168ace392718d68b58a402533c897d`. Patches, in order, hashes checked on the host:

| strip | sha256 |
| --- | --- |
| `-p1` hook | `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852` |
| `-p0` wt-setup | `fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e` |
| `-p0` fanout | `f8bcd9873461ecf7984b5985940a07af88b7f4fa8e12af0a58112d9629cc9873` |
| `-p0` refusal | `a2e31ad85910e5b87f08827951fbf706fd8715cc7caf96d37e5aa2a64df53faf` |

rustc/cargo 1.98.1 from `/tmp/rust-1.98.1-root/bin`. `CARGO_TARGET_DIR=/tmp/moq-hook-target`. `CARGO_BUILD_JOBS=1`. Offline. One cargo process. Command:

```text
cargo test -p moq-relay --offline --features spike-fixture --test fanout -- --test-threads=1 --nocapture fetch_refusal_exposes_nothing_and_last_pull_drops
```

`2e8d3536` did not compile. `std::pin::pin!` borrows the fetch until the function ends (`E0505` at the `drop(fetched)` on `live-b` and `live-d`). Hoisting the `live-d` subscribe bindings out of that pin scope was required after the scope was added (`E0382`). Those edits do not change the pending-read asserts. The binary that then ran also printed three edge lines. It still failed the strict assert. Log `/tmp/mj132-incomplete-2e8d.log` on the host. `CARGO_STATUS=101`. 0 passed, 1 failed, 4 filtered, 0.87s. Binary `/tmp/moq-hook-target/debug/deps/fanout-23fe6c820d7a5f2a`.

Measured on `live-b`, account 3, phase 1 already `(2, true), (2, false)`:

- Before any later group, `read_frame` of the unwritten second frame was still pending after 200ms. Edges: `(3, true)` only.
- After group 1 was written and the subscribe read completed, that same read was `Some(Err(Old))`. Edges were still `(3, true)` only. A subscribe was already held, so this line does not say whether the fetch `Pull` had dropped.
- After the subscribe was dropped, with the fetch handle still held and the read already `Old`: `(3, true), (3, false)`.

The subscribe drop was the last relay `Pull`. The fetch guard had already ended. The client handle was still in scope. The second read was not pending when that happened: publishing group 1 made it `Error::Old`. While group 0 was still the only group, the read did stay pending and the session edge stayed open. The strict assert rejected `Err(Old)`. It was not edited to expect `[true, false]`.

`/tmp/moq-refusal-2e8d` was removed. `/tmp/moq-hook-target` was kept. No cargo or rustc process was left. Product tree was not edited. This is not a passing fixture and not a full gate.

## Why group 1 made the read `Old`

`50c5f0e` did not prove the guard dropped while group 0 was still the live edge. It proved the experiment ended the edge.

`Subscriber::recv_group` documents the rule: the default [`Delay::max`] is [`Duration::ZERO`], which takes the live edge and writes the rest off. The budget stays on a group already handed out. If that group stalls while newer data advances, its pending frame read ends with `Error::Old` (`track.rs` around the `recv_group` docs, and again on the ordered cursor). `TrackState::poll_drifted` is that check. A successor a full budget behind the edge convicts the older key. With a zero budget, the successor's arrival is enough. `TrackState::evict_group` aborts the cached group with `Error::Old` so a consumer still reading does not park forever. `Fetching::poll_answer` returns that same `Error::Old` when `judges_drift` is set and `poll_drifted` is true.

So opening group 1 is terminal cleanup of group 0. The second read is no longer an outstanding pull. The later `(3, false)` on subscribe drop is consistent with that cleanup already having released the fetch `Pull` while the subscribe still held the session. It is not a measurement of a fetch that was still pending.

## Same open group, not a successor

The refusal patch is now `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81`. Not compiled. Hook hash unchanged. `pin!` is inside a block so `drop(fetched)` is outside the borrow (`E0505`). `live-d` hoists the subscribe bindings out of that block (`E0382`). Those are the compile fixes. The pending-read asserts are unchanged.

`live-b` and `live-d` no longer append group 1. Each writes frame 0 of group 0 and leaves the producer unfinished. The fetch reads frame 0 and parks `read_frame` on frame 1. The subscribe then `recv_group`s and reads frame 0 of that same group. `holds_open` still requires the second fetch read to be pending before the overlap assert and again before the first drop. No successor is published, so the zero-delay rule has nothing to convict.

- `live-b`: drop the subscribe first. The account must stay `[true]` while frame 1 is still pending. Dropping that pending read is `[true, false]`, before the session closes.
- `live-d`: drop the pending fetch first. The account must stay `[true]` while the subscribe is held. The subscribe drop is `[true, false]`, before the session closes.

A subscribe and a fetch are separate consumers (`subscribe` and `fetch_group`). Nothing in this path refuses two readers of one open group, so the overlap stays on that group. Independent tracks are not required for session coalescing. If a later run shows `subscribe(None)` will not deliver the already-open group, that is an API limit to record then, and the fallback is two tracks on the same session. This patch does not take that fallback.

`Error::Old` from the group-1 run stays the evidence of live-edge cleanup. This fixture does not try to keep a read pending after a successor. Last-pull acceptance is the same: the last still-pending operation emits `[true, false]` before the session drops.

## Framework run of `dc817e91`

Slot taken `2026-11-29T18:35Z`, released after the run. Tree `/tmp/moq-refusal-dc81` was a `git archive` of `4a6f522483168ace392718d68b58a402533c897d`. The four patches above were applied with no extra edits. rustc/cargo 1.98.1, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, offline, one cargo process.

```text
cargo test -p moq-relay --offline --features spike-fixture --test fanout -- --test-threads=1 --nocapture fetch_refusal_exposes_nothing_and_last_pull_drops
```

`CARGO_STATUS=0`. `fetch_refusal_exposes_nothing_and_last_pull_drops ... ok`. 1 passed, 4 filtered, 2.20s. Compile of the test profile finished in 55.85s. Binary `/tmp/moq-hook-target/debug/deps/fanout-23fe6c820d7a5f2a`. Log lines: `fetch refusal=unauthorized` and `fetch cases=subscribe_then_fetch,same_open_group_fetch_last,same_open_group_subscribe_last,refusal_then_same_session_fetch`. Host log `/tmp/mj132-same-group-dc81.log`.

The strict pending-read asserts were the ones in the patch. Both drop orders and the same-session fetch after `Unauthorized` ran. No product edit. Tree removed. Target kept. No cargo or rustc left. This is the same-open-group fixture, not a full gate.
