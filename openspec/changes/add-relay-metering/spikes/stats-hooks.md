# Payload hooks at moq pin 4a6f522483168ace392718d68b58a402533c897d

Read-only. No product change and no moq fork. Checkout: `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522`. Short rev `4a6f52248`.

This spike replaces the claim that the relay can bill by reading frames itself. An application read of a frame is not `Delivery::deliver`. `Bill::default().deliver` counts nothing. `Session::stats` is a transport sample.

## What compiled

`spikes/hook-probe` depends on `moq-net` git rev `4a6f52248`, feature `async`. `cargo check --offline` of that package succeeds. Its `main` only calls `moq_net::stats::Bill::default().deliver(4)` and names `moq_net::session::Stats`. That is the public surface. It does not run two tracks, two broadcasts, cancellation, two readers, a fetch, a datagram, or a peer close. Those paths are not reachable as interception hooks on this pin, so that fixture cannot be compiled here.

A throwaway bin that named `Meter`, `Scope`, and `Delivery` was type-checked against the same package and then deleted so the probe still checks. rustc reported:

- `error[E0603]: struct Meter is private`
- `error[E0603]: struct Scope is private`
- `error[E0603]: struct Delivery is private`
- `error[E0624]: associated function new is private` on `Delivery::new`

## What the pin actually does

`stats.rs` module docs (lines 110–118): `Registry::report` prunes broadcast entries no longer referenced. `Registry::snapshot` never prunes. A live registry still holds one row per broadcast path still referenced. Enabling it does not give an interception hook. Do not construct a `Registry`. Do not depend on `moq-stats`.

`stats::Session` (1467) is public. Its inner (1486) is private. `Session::default` drops every bump. `SessionTraffic` (1519) keeps `sent` and `received` as private atomics. An application cannot read them.

`Scope` (1989), `Meter` (used by `meter()` at 2048), `Delivery` (1893), and `Subscription` (returned at 2079) are `pub(crate)`.

- `Meter::bytes` (1866) and `Meter::datagram` (1833) are `pub(crate)`.
- `Scope::meter` (2048) resolves broadcast counters. Excluding every broadcast does not leave an owner-only payload meter. The comment at 2050 says an excluded path counts nowhere, including the session label.
- `Bill` (1962) is public. `Bill::deliver` (1974) counts only when the inner `Scope` is `Some`. `Bill::default` has no getter and counts nothing. `Scope::bill` (2065) is `pub(crate)`.
- `track::Subscriber::bill` (9831) is public and returns that `Bill`. An untagged subscriber's bill is empty. `with_stats` builds the `Session` from a registry handle, which creates broadcast rows. That is not a callback.
- Ingress is `frame::write_deferred` (1375–1382): `stats.bytes(len)` runs when the chunk is accepted, immediately before `buf.write_chunk`. That is model ingress. It is not a public callback.
- Egress is `coding/writer.rs` (403 and 415) calling `Delivery::deliver`. One call settles every frame, or a partial payload, up to the acknowledged offset (1936–1951). `through` never goes backward. Reset and lost bytes are not delivered. An application that has read the frame has not observed this acknowledgement.
- `Scope::subscribe` (2079) bumps `subscriptions_started` and, on the publisher side, a viewer refcount. `Subscription`'s drop bumps the end. That is per subscribe, inside the crate. It is not one first/last transition callback for the session.
- `Scope::fetch` (2102) increments a fetch counter. `track.rs` `fetching` (6624) calls it. Fetch payload still goes through frame meters. A fetch is not a subscribe guard.
- Datagrams: `datagram.rs` `push` (340) calls `meter().datagram(payload.len())` on insert. `Consumer::poll_recv` (629–630) calls it again on local take unless delegated. That take is the consumer reading its buffer. It is not a transport acknowledgement.

`moq_net::Session::stats` (318) returns a sampled `Stats`. `bytes_sent` and `bytes_received` come from `transport::Wire` (1013–1014) on a 100 ms cadence. They are not `Delivery::deliver`.

`moq-relay` `connection.rs` `session_bytes` (467–472) puts those transport totals on the lease end event. `moq-auth` `Consumer::close` (402) reports the bytes it is given. `Drop` for `Held` (412) reports zero bytes. Neither is model payload and neither is per frame.

`moq_net::Session::abort` (340) closes a session the caller already holds. Iroh `run` (`iroh_sessions.rs` 171) calls it on shutdown or expiry. `spawn_web_decider` (`lib.rs` 158–197) grants `Consumer::fixed` and returns. It does not hold the `moq_net::Session`. The live WebTransport owner is `moq-relay` `supervise` (412–448), which this crate does not control.

`moq_net::bandwidth::Limit` is a cap handle. It has no cumulative total. The WHIP rail `INGEST_CAP_BPS` = 2_500_000 stays that per-publisher rail. `moq_tokio::Connection` on the edge is the dial, not a second meter.

`main.rs` `settings` (30–57) reads process environment once. Watchers in that file watch keys and certificates. They do not watch `relay.env`.

## Smallest upstream instrumentation

Not implemented. Do not fork moq in this repository until a review accepts the contract and the pin.

Add an optional observer on `stats::Session` that `Session::default` can carry with no `Registry` and no broadcast row. One `Arc` and one virtual call per chunk, datagram, subscribe, or fetch. No path map inside moq.

```text
reserve_ingress(bytes) -> bool   before write_deferred commits the chunk
reserve_egress(bytes) -> bool    before the writer accepts payload for this peer
settle_egress(bytes)              from Delivery::deliver, settled bytes only
release_egress(bytes)             reset or lost offsets that were reserved and not delivered
reserve_datagram(bytes) -> bool   before Producer::push inserts
datagram_taken(bytes)             Consumer::poll_recv local take; not an ack
begin_pull(kind) -> bool          first subscribe or first fetch on this session
end_pull(kind)                    last subscribe or last fetch on this session
```

`false` from a reserve or `begin_pull` means moq does not commit that chunk, datagram, subscribe, or fetch. Closing the session stays the relay's job, through `Session::abort` on a session it holds, or through the supervise end hook below. A refused subscribe or fetch does not abort the publisher.

WebTransport reservation cannot be a counter in `spawn_web_decider`. The smallest moq-relay change is one `on_end: Box<dyn FnOnce()>` argument to `supervise`, invoked once on `session.closed`, `lease.ended`, and shutdown, beside the existing `lease.close`. The relay reserves only when that guard is installed, which is after acceptance. Handshake refusal and cancellation before acceptance never reserve. Iroh already owns `run`; a local guard around `run` needs no Iroh fork.

Cost if both patches land: the observer trait and the seven call sites above in moq-net, plus one callback argument in moq-relay `supervise`. No new authenticator, no registry, no per-byte log.

Until those patches exist, the two-track fixture is not evidence. This file is the evidence that the pin does not provide the hook.

Review of `8c8ebe42` keeps that negative result and tightens the hook the scratch probe must show. Reserve before `write_chunk` and before `poll_write` / `poll_flush`. Commit ingress only after the write succeeds. Settle observed delivery once per writer range. Refund only a confirmed remainder. Do not treat `Closing::drop` or `Writer::drop` as proof of non-delivery. Delegated datagrams bill at the wire handoff, not also at `poll_recv`. `is_tracked` must not discard a registry-free observer. Do not call the quota primitive under the datagram state lock. WebTransport needs an admission context from the verified grant, not only an `on_end` callback. The cost is unmeasured. The probe stays out of `native/vendor` and does not move the production pin.
