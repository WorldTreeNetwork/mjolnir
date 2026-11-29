# Combined relay spike at moq `4a6f52248`

Scratch only. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. Full metering stays off unless `MJOLNIR_RELAY_LIMITS` is exactly `true` and `MJOLNIR_RELAY_LIMITS_PHASE` is exactly `mint_iroh`. This note does not accept the full matrix. Parent review is next.

Base: `4a6f522483168ace392718d68b58a402533c897d`.

Apply with `patch -p0`, in order, onto a copy of that tree:

| order | patch | sha256 | prior mjolnir commit |
| --- | --- | --- | --- |
| 1 | `moq-4a6f52248-hook.patch` | `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852` | `0707ff5a9814c13bb4aea452e152a32695935904` (bytes unchanged) |
| 2 | `moq-4a6f52248-wt-setup.patch` | `77cb5e8830ed7aa6df87a235987e7ad7f657473ba206fea18d7ba8c1e2efd92e` | replaces `de7fae334df4b0ab4315a94b29997c2ac8f0592a` |
| 3 | `moq-4a6f52248-fanout.patch` | `4c68570ad3a1bc3279476a1c235e3167663e4adf80d8b4cf4090bdd8e9e207ec` | replaces `f5827f5e31e3de34af474408f8d284712168e8c9` |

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

Setup guard:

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

No other driver is required. `relay.rs` retains the accepted connection `JoinHandle` only while `capture_connections` is on. `connection.rs` records `SetupBranch::OkErr` only when `request.ok` returns `Err`, and `SetupBranch::Supervised` only after that call returns `Ok`, before `supervise`.

## Identity

`canonical_owner` is string extraction of the first path segment. It is not a 32-byte base58 check and it is not the product JWT verifier. The fixture decider returns a fixed grant. The test prints `identity=simulation decider=fixed-grant verifier=none roots=t/<label>`. `t/alice` is that simulation.

## Framework run

`dorje@100.121.90.25`, rustc 1.98.1, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, offline, `--test-threads=1`. One cargo process. Exit 0.

```text
datagram negotiated=Some(Version(Lite(Lite06)))
datagram ingress={1: 8} egress={2: 8, 3: 8}
datagram oversize=Err(FrameTooLarge)
datagram wire-wide=Ok(2)
datagram cases=same_name_two_readers,oversize_release,no_second_take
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

## Coverage that this run does not claim

- IETF drafts were not negotiated. Datagrams ran on lite-06, which is the version the publisher printed.
- Fetch refusal, partial cancel, and mixed subscribe/fetch occupancy were not added. The fetch that ran is one group, ingress 32 once, egress 32 once.
- A 65536-byte datagram append returned `FrameTooLarge` and the datagram maps stayed `{1: 8}` and `{2: 8, 3: 8}`. A 4000-byte append returned `Ok(2)` and the datagram egress map did not gain an entry. Stream ingress and stream egress stayed empty for that test. The second datagram read timed out at 50ms.
- Owner roots are the simulation above, not a product JWT.
