# add-edge-roster

> **ACTIVE BUILD — local implementation accepted, fold authorized**
>
> Parent reconciliation: contract accepted at `0636478a` (`87911b26`),
> server/client repairs and three-browser evidence at `fb9f7367`, and final
> retry guard at `330b11df` independently accepted in review `4d346b56`.
> All implementation tasks are checked. This is local roster readiness only;
> Safari, independent networks, deployment and the downstream same-owner
> open/protected isolation row (`mjolnir-rurh.11.1`) retain their separate gates.
> The historical proposal below describes the original addition.

## Why

A named-peer page can only subscribe to paths it was invited with. The accepted edge (`4bd94d1d`) admits, publishes, and subscribes, and it already keeps a relay announce consumer so WHEP can see catalogs. It has no authorized stream of who is publishing. The 2026-11-25 spike polled `GET /roster/<room>` outside `moq-webrtc`. That poll is not this contract.

## What

- Add one roster read on the existing edge, authorized by the same open-room token and full root already required for media. A token with no subscribe overlap is refused. A narrower subscribe pattern returns only the suffixes it matches.
- The body is a server-sent event stream: one snapshot from a counted Lite05 or Lite06 peer, then present and absent changes. The announced suffix is already relative to the token root. The name keeps gateway identity, including a dot inside a segment and valid UTF-8. A dot-leading segment, a control, and a percent-encoded alias are omitted. `data` is JSON. A closed or unsynced cursor does not authorize a snapshot.
- Reuse the pooled relay session. Do not open another QUIC connection per viewer. One generation holds the extra pool ref and one of four stream slots, and releases each exactly once.
- Keep the room client unchanged until this contract is accepted. After acceptance it uses `fetch`, replaces the set on reconnect, and admits each new suffix before opening a peer connection.

## Impact

- Capabilities: ADDED `webrtc-edge` roster requirement in this change. No living `webrtc-edge` spec to modify.
- ADRs: none.

## User journey & surfaces

A third client that already holds an open-room token opens one roster stream. Two publishers start and stop `alice/cam` and `bob/cam`. The edge enqueues each present and absent change within one second of observing it while the stream is healthy. Delivery to the socket is a separate five-second bound. A token for another root gets nothing from this stream. Empty means a snapshot of `[]` from a synced open cursor. A bad token, a root mismatch, drain, expiry, or a version without a counted initial set refuses the stream and does not publish media. A name the gateway would admit, including `alice/cam.main`, is eligible. A hidden segment is not.

No new UI because the room page does not grow a roster control in this change. The stream is the surface. Page consumption is a later task after acceptance, still on the existing room page.

## Out of scope

- `.12` upstream and validation docs (other lane).
- `.13` and `.15` closure, fold, eight PeerConnections, Safari, three networks.
- `.4` metering and any shared relay edit beyond the roster read on the edge.
- Production deploy, firewall, and upstream push.
- Protected-room rendering, roster of hidden or credential paths, and a seamless publish rollback.
- The browser `EventSource` class. It cannot send `Authorization` or `x-mjolnir-root`.
