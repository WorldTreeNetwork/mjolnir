# Combined relay spike at moq `4a6f52248`

Scratch only. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. Full metering stays off unless `MJOLNIR_RELAY_LIMITS` is exactly `true` and `MJOLNIR_RELAY_LIMITS_PHASE` is exactly `mint_iroh`. This note does not accept the full matrix. Parent review is next.

Base: `4a6f522483168ace392718d68b58a402533c897d`.

Apply onto a copy of that tree, in order. The hook patch uses `a/` and `b/` paths, so its strip is `-p1`. The others are `-p0`.

| order | patch | sha256 | strip |
| --- | --- | --- | --- |
| 1 | `moq-4a6f52248-hook.patch` | `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852` | `-p1` (bytes unchanged from `0707ff5a`) |
| 2 | `moq-4a6f52248-wt-setup.patch` | `fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e` | `-p0` |
| 3 | `moq-4a6f52248-fanout.patch` | `f8bcd9873461ecf7984b5985940a07af88b7f4fa8e12af0a58112d9629cc9873` | `-p0` |
| 4 | `moq-4a6f52248-refusal.patch` | `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81` | `-p0` |
| 5 | `moq-4a6f52248-datagram-send.patch` | `c6cc42dae3e937dbe9ec48a693ff1c44d72c00993c245dffa265b27b12cc30c6` | `-p0` |
| 6 | `moq-4a6f52248-chunk-remainder.patch` | `a385d6570cd3a74b5aac3a6e59e3561fa3ed45f85f9321d61ad37fc0b77c520d` | `-p0` |
| 7 | `moq-4a6f52248-canon-scatter.patch` | `892a88ce8d7f5e503a2d5205c7d1fb33c135eaebd46e419f3646834588463458` | `-p0` |

Row 5 is the accepted scripted datagram send-failure fixture. Row 6 is the accepted writer remainder. Row 7 is the canonicalization and scatter/buffered cancel fixture. It does not replace rows 5 or 6. Boundary: `spikes/canon-scatter.md`. Hook hash is unchanged.

The setup patch applies without the permit patch. The fanout test does not: its book implements `Reserve` from the permit patch. `cluster.rs` and `lib.rs` are in both later patches; apply setup first.

## File inventory

Permit, unchanged:

- `Cargo.lock`
- `rs/hook-ext/Cargo.toml`
- `rs/hook-ext/src/main.rs`
- `rs/moq-net/Cargo.toml`
- `rs/moq-net/src/bin/hook_stream.rs`
- `rs/moq-net/src/coding/writer.rs`
- `rs/moq-net/src/hook_spike.rs`
- `rs/moq-net/src/ietf/mod.rs`
- `rs/moq-net/src/ietf/publisher.rs`
- `rs/moq-net/src/lib.rs`
- `rs/moq-net/src/lite/mod.rs`
- `rs/moq-net/src/lite/publisher.rs`
- `rs/moq-net/src/model/broadcast.rs`
- `rs/moq-net/src/model/datagram.rs`
- `rs/moq-net/src/model/frame.rs`
- `rs/moq-net/src/model/group.rs`
- `rs/moq-net/src/model/track.rs`
- `rs/moq-net/src/stats.rs`

Setup guard (`spike-fixture` is off unless the test names it; `rs/moq-relay/Cargo.toml` carries that feature and the two `required-features` targets):

- `rs/moq-relay/Cargo.toml`
- `rs/moq-relay/src/auth/refresh.rs`
- `rs/moq-relay/src/cluster.rs`
- `rs/moq-relay/src/connection.rs`
- `rs/moq-relay/src/lib.rs`
- `rs/moq-relay/src/relay.rs`
- `rs/moq-relay/src/slots.rs`
- `rs/moq-relay/tests/integration/auth_lifetime.rs`
- `rs/moq-relay/tests/wt_setup.rs`

Fanout, fetch, and datagram, applied on top of the setup files:

- `rs/moq-relay/src/cluster.rs`
- `rs/moq-relay/src/lib.rs`
- `rs/moq-relay/src/observe.rs`
- `rs/moq-relay/tests/fanout.rs`

The hook patch also adds `rs/hook-ext/Cargo.toml`, `rs/hook-ext/src/main.rs`, and the `hook-ext` entry in `Cargo.lock`. A tree that omits those three is not this inventory. The run below was `git archive` of `4a6f52248` plus the three patches, including those files.

`observe::session` takes a closure. The registry `session()` call runs only when no book is installed. `Session::observer` does not replace a registry row that was already built.

Branch capture, the hold gate, and `note_setup` compile only with `--features spike-fixture`. Recording stays off until `record_branches(true)`. The branch vec is capped at 8 and the captured connection vec at 4. Dropping the hold future clears `WAITING`. `wait_for_hold` gives up after 2 seconds. `arm_hold` and `disarm_hold` clear `WAITING`.

`relay.rs` retains the accepted connection `JoinHandle` only while that feature is on and `capture_connections` is on. Otherwise the handle is dropped, which detaches the task. `connection.rs` records `SetupBranch::OkErr` only when `request.ok` returns `Err`, and `SetupBranch::Supervised` only after that call returns `Ok`, before `supervise`, and only while recording is on.

## Identity

`canonical_owner` is string extraction of the first path segment. It is not a 32-byte base58 check and it is not the product JWT verifier. The fixture decider returns a fixed grant. The test prints `identity=simulation decider=fixed-grant verifier=none roots=t/<label>`. `t/alice` is that simulation.

## Framework run

`dorje@100.121.90.25`, tree `/tmp/moq-repro-4a6f522` (clean archive plus the three patches, `rs/hook-ext/Cargo.toml` present), rustc 1.98.1, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, offline, `--features spike-fixture`, `--test-threads=1`. One cargo process. Exit 0.

```text
datagram negotiated=Some(Version(Lite(Lite06)))
datagram ingress={1: 8} egress={2: 8, 3: 8}
datagram oversize=Err(FrameTooLarge)
datagram wire-wide=Ok(2)
datagram cases=same_name_two_readers,client_model_too_large,wire_wider_than_max_not_queue,no_second_take
datagram wire-wide=Ok(2) note=sequence-not-queue
fetch ingress={4: 32} egress={5: 32}
fetch cases=one_group_fetch
fanout ingress={6: 32} egress={7: 32, 8: 32}
fanout book-alive ingress={6: 32} egress={7: 32, 8: 32}
fanout cases=known_n_two_sessions
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.24s

wt-setup identity=simulation decider=fixed-grant verifier=none roots=t/<label>
wt-setup refusal class=timeout
wt-setup t=405.951347ms pre-grant timeout slot=0
wt-setup t=416.974185ms bob established
wt-setup t=425.560245ms alice slot=1 before setup deadline
wt-setup refusal class=timeout
wt-setup t=821.593321ms alice setup deadline slot=0 bob=1
wt-setup refusal class=cap
wt-setup t=834.269181ms alice established; open room refused; bob=1
wt-setup t=840.709497ms eve connection-task abort elapsed=227.886µs branches=[] bob=1
wt-setup t=850.459104ms bob established on moq-lite-02
wt-setup t=908.316033ms dave request.ok Err version=moq-lite-02 elapsed=866.891µs branch=OkErr bob=1
wt-setup t=926.148638ms carol slot=1 drain armed
wt-setup refusal class=cancel
wt-setup t=1.127916558s drain released carol=0 bob=0 class=cancel
wt-setup cases=pregrant,post_reserve_timeout,established_cap,request_ok_branch,connection_abort,drain
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.13s
```

Dave is a second relay whose listen and client version lists are only `moq-lite-02`. The client task is cancelled and awaited, then 50ms passes so the close reaches the server, then the gate is notified. `request.ok` recorded `[OkErr]` and the slot was released in 867µs. Bob's slot stayed 1. On the default version the same cancel recorded `Supervised`: lite-06 `start_lite` returns `Ok` before the peer is read. That run is why Dave is pinned. Slot count is not the branch.

Eve aborts the `JoinHandle` retained from `tokio::spawn(conn.run())` for that accept. The relay `run` task was still unfinished. Branches stayed empty, so `request.ok` had not been entered. Eve's slot dropped in 228µs and Bob stayed 1. The later drain is a different relay and still drops Bob with Carol.

## Later Framework run

Same command, same target, one job, exit 0. Fanout 5 passed in 2.51s. `wt_setup` 2 passed in 1.15s.

```
datagram negotiated=Some(Version(Lite(Lite06)))
datagram ingress={1: 8} egress={2: 8, 3: 8}
datagram oversize=Err(FrameTooLarge)
datagram wire-wide=Ok(2) note=sequence-not-queue
datagram second-reader=Err(Elapsed)
datagram cap ingress={4: 8} egress={6: 8} got=1 missed=1 releases=0
pull edges both=[(8, true)] after_fetch=[(8, true)] after_subscribe=[(8, true), (8, false)]
fetch refusal=timeout begin_pull false did not return
fetch ingress={10: 32} egress={11: 32}
fanout ingress={12: 32} egress={13: 32, 14: 32}
fanout book-alive ingress={12: 32} egress={13: 32, 14: 32}
wt-setup cases=wide_root,malformed_closed,owner_lock
dave request.ok Err version=moq-lite-02 elapsed=1.132448ms branch=OkErr bob=1
eve connection-task abort elapsed=420.697µs branches=[] bob=1
```

## Coverage that this run does not claim

- IETF drafts were not negotiated. Datagrams ran on lite-06. `spikes/lite06-profile-steer.md` is not in the relay binary. Flag-off negotiation is unchanged. No Iroh session negotiated lite-06. Product mint/Iroh at `3cf09e91171880528a06fd3836a34c7b67bd509c` was not edited. Keeping lite-06-only did not require an API change in this spike.
- Known-N, fetch, and the successful datagram assert map length and the sum of the lengths. This run: known-N `{12: 32}` / `{13: 32, 14: 32}`, fetch `{10: 32}` / `{11: 32}`, datagram `{1: 8}` / `{2: 8, 3: 8}`.
- `FrameTooLarge` on 65536 bytes is the publisher client model. `Ok(2)` on 4000 bytes is sequence 2. Neither is `send_datagram` returning `Err`.
- One datagram-egress reserve was allowed and the second reader timed out. Ingress stayed `{4: 8}`, egress stayed one entry of 8, and datagram-egress releases stayed 0. That is a reserve refusal, not a queue error and not an ingress refund.
- Subscribe then fetch kept one session-pull edge open. After the subscribe drop the same account recorded `(8, false)`. `begin_pull` returning false did not make the next fetch return within 1s, and it added no pull edge. That is not a proven fetch Cancel.
- Wide protected roots (`t/alice/extra/room`, `t/alice/a/b/c`) share `alice`. `t/~open/room`, a trailing extra open segment, `t/alice`, and a non-`t` root return none. Two overlapping `Slots::reserve` calls at max 1 admit one owner; `bob` is independent. This is not a JWT verifier. The setup decider is still the fixed grant.
- Not run: product EdDSA assess, mixed Iroh and WebTransport on one owner, partial fetch cancel, a real `send_datagram` `Err`, multi-chunk partial accept, canonicalization refund-once, buffered scatter cancel, and a late observation after the session slot is released. Helper writer probes in the permit patch were not repeated.

## Refusal fixture run

`moq-4a6f52248-refusal.patch` applies after the three patches above. The hook file hash is unchanged. `Fetching::poll_answer` returns `Error::Unauthorized` when `pull_refused` is set. `81aa1982` did not compile into this run: a scaleless frame timestamp has to be the group key, and a cold fetch of a group behind a later live edge returns `Stream(Old)`.

Framework `dorje@100.121.90.25`, clean `git archive` of `4a6f522483168ace392718d68b58a402533c897d` at `/tmp/moq-refusal-a1ea`, then the four patches in the table. rustc 1.98.1 `(48a229cea 2026-09-01)` from `/tmp/rust-1.98.1-root/bin` (not `cargo +1.98.1`). `CARGO_TARGET_DIR=/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, offline, one cargo process.

```text
cargo test -p moq-relay --offline --features spike-fixture --test fanout -- --test-threads=1 --nocapture fetch_refusal_exposes_nothing_and_last_pull_drops
```

`CARGO_STATUS=0`. `fetch_refusal_exposes_nothing_and_last_pull_drops ... ok`. 1 passed; 4 filtered out; finished in 0.88s. Log line `fetch refusal=unauthorized`.

Subscribe-then-fetch on `live` reads the subscribe (`recv_group` then `read_frame`) and the fetch. The new account is `[true]` while both are held, still `[true]` after the fetch drop, and `[true, false]` after the subscribe drop, with the session and subscriber origin still held. Fetch-then-subscribe on `live-b` read one frame of an unfinished group and did not poll a second frame. Overlap was `[true]`. After the subscribe drop and a 200ms sleep the account was `[true, false]` while the client fetch handle was still in scope. The assert in `30bccd69` was changed to expect that. That was matching the log. It is not the contract. The client handle is not the relay `Pull`, and the sample did not show a read still pending. See `spikes/pull-lifetime-4319c53e.md`. Refusal on `live-c` returned Unauthorized, the edge list and byte maps stayed unchanged, then the same session read `fetch_group(0)` after `refuse_pulls` was cleared and the new account was `[true]`.

Slot marker after the run: `/tmp/mj132-slot-released`. `/tmp/moq-refusal-a1ea` was removed. `/tmp/moq-hook-target` was kept. No cargo or rustc process was left. This is not a full-gate claim. The other fanout tests were filtered out.

The refusal patch is now `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81`. It keeps the `live` and `live-c` cases. `live-b` and `live-d` stay on one unfinished group 0: the fetch parks on an unwritten second frame, and the subscribe reads frame 0 of that same group. They do not append a successor. `pin!` is scoped so the fetch handle can drop after the pending read. Not compiled. Packaging holds Framework. The `Err(Old)` from publishing group 1 remains live-edge cleanup, recorded in `spikes/pull-lifetime-4319c53e.md`.
