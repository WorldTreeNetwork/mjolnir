# Hook spike at moq `4a6f52248`

Scratch only. The production pin and `native/vendor` are unchanged. The shared checkout `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522` was not edited. The patch is `moq-4a6f52248-hook.patch` against that pin. Apply it to a copy, then:

```bash
export CARGO_TARGET_DIR="$MJOLNIR/native/mjolnir_relay/target"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
cargo run --offline --bin hook_stream -p moq-net --features hook-spike
```

`CARGO_TARGET_DIR` is the existing relay target so crates.io units are reused. The moq checkout path differs, so `kio`, `moq-pattern`, and `moq-net` rebuild once. Do not cargo-clean that target. The clone used for this run was `/tmp/moq-hook-4a6f522` (APFS clonefile of the 234M checkout).

Last run, dev profile, incremental off, one job, offline:

```text
hook-spike pin=4a6f52248 owner_a_committed=40 owner_b_committed=12 owner_b_settled=40 owner_b_released=40 pulls=0
```

## What that line is

Two `Reserve` ledgers. Owner A is the publisher. Owner B is the reader and a second publisher. No registry row is created (`Session::observer`, `inner` stays `None`).

- A refused name (`track("missing")`) is `NotFound` and does not `begin_pull`.
- Two confirmed subscribes go through `Subscribing::poll_ok` (the wire path's guard). Pulls on B go 2, then 1, then 0. A's pulls stay 0. A publisher's track-lifetime `Subscription` is not a reader pull.
- A 33-byte frame against an in-flight cap of 32 is `Error::Cancel` before the group commit. Committed stays 0 and nothing is released, because the reserve never stuck.
- Two tracks then commit 16 payload bytes each on A (32). B's ingress counter stays 0 for those writes.
- `fetch_group(1)` resolves the cached group. B's pulls are 1 while the fetch and the returned group meter are alive, then 0. The pull `Arc` sits in the meter tail, so `group::Consumer` does not grow (the 184-byte cap).
- One datagram of 8 bytes is reserved outside the datagram state lock and commits on A (40). The reader's `poll_recv` commits 8 on B.
- B writes 4 ingress bytes on a second broadcast. A stays 40. B's committed total is 12.
- An egress `Writer` reserves 40, the send stream fails, and `release_unwritten` releases 40. Settled stays 0.
- A second writer takes 40 bytes, `poll_acked` stays pending, and dropping the writer does not settle or release.
- A third writer gets `Acked::Delivered` and settles 40 once.

## What this is not

This is not a full meter and not a relay quota.

- No WebTransport setup context, no Iroh session, no product `Quota` bucket.
- `Bill::default()` still counts nothing. The negative fixture in `spikes/hook-probe` stays.
- `Producer::consume` still installs `Scope::default()`. The proof calls `with_stats` after that.
- `Writer::frame` now returns `false` when the reserve fails and records nothing, but lite and IETF publisher call sites still ignore that bool. A refused fanout reserve does not yet stop a header that was already buffered.
- Whole-frame `group::Producer::write_frame` is what this binary runs. `frame::write_deferred` has the same reserve/commit/release order and was not the path this process executed.
- Datagram `poll_recv` removes the datagram from the buffer before it reserves. A refused read-side reserve does not commit, and it cannot put the datagram back. The delegated `emit_datagram` path reserves first and commits only when `sent` is true; this binary does not open a session, so that branch did not run.
- The late-FIN case is a local `Writer` drop while `poll_acked` is pending. It is not a peer RESET or a QUIC FIN on a real connection.
- One synthetic `SendStream`. Not two relay readers of one frame, and not a multi-track wire session.
