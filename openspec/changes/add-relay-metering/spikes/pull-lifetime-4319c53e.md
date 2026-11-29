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
