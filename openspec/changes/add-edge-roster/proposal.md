# add-edge-roster

> **PENDING**

## Why

A named-peer page can only subscribe to paths it was invited with. The accepted edge (`4bd94d1d`) admits, publishes, and subscribes, and it already keeps a relay announce consumer so WHEP can see catalogs. It has no authorized stream of who is publishing. The 2026-11-25 spike polled `GET /roster/<room>` outside `moq-webrtc`. That poll is not this contract.

## What

- Add one roster read on the existing edge, authorized by the same room token and full root already required for media.
- The body is a server-sent event stream: one snapshot, then present and absent changes for open broadcasts under that root.
- Reuse the pooled relay session. Do not open another QUIC connection per viewer.
- Keep the room client unchanged until this contract is accepted.

## Impact

- Capabilities: ADDED `webrtc-edge` roster requirement in this change. No living `webrtc-edge` spec to modify.
- ADRs: none.

## User journey & surfaces

A third client that already holds an open-room token opens one roster stream. Two publishers start and stop `alice/cam` and `bob/cam`. The stream shows each present and absent change within one second of the edge observing the relay announcement. A token for another root gets nothing from this stream. Empty means a snapshot of `[]`. A bad token, a root mismatch, drain, or expiry ends or refuses the stream and does not publish media.

No new UI because the room page does not grow a roster control in this change. The stream is the surface. Page consumption is a later task after acceptance, still on the existing room page.

## Out of scope

- `.12` upstream and validation docs (other lane).
- `.13` and `.15` closure, fold, eight PeerConnections, Safari, three networks.
- `.4` metering and any shared relay edit beyond the roster read on the edge.
- Production deploy, firewall, and upstream push.
- Protected-room rendering, roster of hidden or credential paths, and a seamless publish rollback.
- The browser `EventSource` class. It cannot send `Authorization` or `x-mjolnir-root`.
