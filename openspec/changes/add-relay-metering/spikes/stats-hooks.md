# Stats hooks at moq pin 4a6f52248

Read-only. No product change. Checkout: `rs/moq-net` at git rev `4a6f52248`.

## What can count bytes

`moq_net::bandwidth::Limit` (`src/model/bandwidth.rs`) is a shared cap handle: `new`, `set`, `get`, `poll_changed`. It holds `Option<Cap>`, not a cumulative total. The relay already passes one into WHIP ingest (`moq_session.rs`, `INGEST_CAP_BPS` = 2_500_000). moq-webrtc's own `Meter` (`vendor/moq-webrtc/src/rate.rs`) charges completed media frames and closes with `Error::RateLimited`. That meter is per publisher and does not return a bill.

`moq_net::stats` (`src/stats.rs`, module docs and `SessionTraffic`) is the cumulative API:

- `bytes` on a scope are model payload bytes. Egress counts payload the peer acknowledged, or that the transport took. Ingress counts payload written into the model. A reset or a lost session does not keep unacknowledged egress.
- `Presence.sent_bytes` / `received_bytes` are those payload bytes rolled to the session's current `(tier, label)`.
- `announced_bytes` is the broadcast name length, not the message. `inflated` is decompressed plaintext. Both are separate from `bytes`.

`Client::with_stats` / `Server::with_stats` attach a `stats::Session`. Untagged sessions are a no-op (`Session::default`).

## Why that registry is not the bill

`Registry` state (`Shared` in `stats.rs`):

- `entries: HashMap<Path, BroadcastEntry>` — one row per broadcast path, and each entry has a map of tiers.
- `sessions: HashMap<Tier, HashMap<Path, SessionCounters>>` — presence per `(tier, label)`.

`Tier` is a `Path`. The label is a `Path` the decider chooses. `Registry::report` is the per-broadcast drain. Using it for every track, every room, or every full root makes one series per path for the life of the process. That is the unbounded cardinality this node refuses.

Presence rows are pruned when the label's last session ends (`closed: true` on the readout). Broadcast rows are not a tenant quota.

## What the implementation may call

Do not construct a `Registry` for billing and do not depend on `moq-stats`.

Count in the relay process, on the session the relay already admitted:

- One struct per canonical owner id (fixed fields only).
- Payload increments at the same moments `stats.rs` documents for `bytes`: ingress when a publisher frame is written, egress when subscriber payload is acknowledged or taken. The hook is the relay's own read of those frames on the admitted session, not a new label in `Registry`.
- If that read is not reachable without turning on `Registry` broadcast rows, stop and send the contract back. Do not enable the registry "temporarily" to get the numbers.

`moq_tokio::Connection` on the edge's `Shared` is the edge's dial to the relay. It is not a second meter.
