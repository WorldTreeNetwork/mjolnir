# add-edge-roster

## What already exists

`Edge::router` on `4bd94d1d` serves `/admit`, `/whip/{*path}`, `/whep/{*path}`, and `/session/{id}`. `admit_identity` requires a bearer, `x-mjolnir-root` equal to the assessed grant root (`t/<owner>/~open/<room>`), and an open room. `open_room` rejects every other root shape.

`moq_session::dial` already does `subscribe.consume().with_hidden(true).announced()` and holds that consumer so catalogs stay visible. Vendor `Consumer::announced` (`moq-net` pin `4a6f522`, `origin.rs`) replays current paths and then live changes. A path stays present across instance replacement. `AnnounceEvent::Present` and `Absent` are the join and leave signals. `Unavailable` and `Available` are not membership changes. Dot segments stay hidden unless `with_hidden(true)`.

The spike's `GET /roster/<room>` was a 700 ms poll in a throwaway harness. The current binary does not serve it.

## Smallest mechanism

`GET /roster` with the same bearer and `x-mjolnir-root` as media. No room slug in the URL. Call `admit_identity` only. There is no broadcast argument.

On success, reserve one of four roster slots for this token, counting a slot that is still being set up. The fifth reservation is the existing service-unavailable status and sends no body. Then take one extra ref on that token's current pool generation. The reservation and the ref are one generation. Each is released exactly once when that generation ends, including a failure before the first byte.

Read `subscribe.consume().announced()` on that pooled subscriber origin. Do not call `scope` with the full grant root. Do not call `with_hidden(true)` on this consumer. The dial watch that already uses `with_hidden(true)` stays as it is and is not the roster cursor.

`moq_session::dial` stores announcements on a fresh subscriber origin. The relay scopes its own publisher origin to `token.root` before the session, and the publisher puts that scoped prefix on the wire. The client joins it to an empty announce-interest prefix. The name on the pooled origin is already the broadcast suffix (`alice/cam`), not `t/<owner>/~open/<room>/alice/cam`. A second `scope(full root)` on that origin matches nothing. Spike `pooled-namespace` (memory `Server`/`Client` on moq-net `4a6f522`, same `with_publisher(scope(root, patterns))` install) is the evidence. `roster-scope` (`8759b6e7`) remains the synthetic absolute-origin result and is not this mapping.

One `AnnounceConsumer` covers the initial read and the live read. Apply `Present`, `Absent`, and `Offline` into a set until `poll_synced` is ready, or until one second has passed. `Unavailable`, `Available`, and an instance replacement do not change the set. A temporarily empty queue is not sync. If `poll_synced` is not ready in that second, send no snapshot: before headers, refuse with the service-unavailable status; after headers, write `event: reset` and end. The vendor cursor allocates its own replay buffer (`origin.rs` routes, pin `4a6f522`) and this change does not bound that allocation. The one-second cutoff is the bound this contract adds. A flood can still allocate inside moq-net until the cutoff.

When sync is ready, write `event: snapshot` and then live `event: present` and `event: absent` from later events on that same cursor. `data` is JSON from `serde_json`: a sorted unique array for the snapshot, one JSON string for a change. A comment line (`:`) every 15 seconds is the heartbeat.

A suffix is kept only when `grant_matches` says the token may subscribe to it and every check below holds. The announced characters are the name. Do not percent-decode. `canonical_broadcast` decodes once, so `alice/%63am` becomes `alice/cam`; the roster must not call it.

- No `%`, `\`, or byte below `0x20`, and no `0x7F`.
- Each segment is non-empty, is not `.` or `..`, does not start with `.`, and is only ASCII letters, digits, `_`, and `-`.
- The whole suffix is at most 512 bytes.

A dot segment is dropped even when the subscribe pattern's literal head is that segment. On this pin, `scope(root, alice/.hidden/**)` lists `alice/.hidden` while `with_hidden` is off. The session under test did not forward that name to the client origin. The filter removes it in either place. A sibling root does not appear, because the relay never forwarded it. A narrow subscribe pattern lists only the suffixes it matches. The token root is still the full open room, and `x-mjolnir-root` must equal it. `open_room` is unchanged. A token with no subscribe overlap of that root is refused with the unauthorized admission status. Publish permission does not widen the roster. An overlapping subscribe grant that currently matches nothing is a snapshot of `[]`.

After the status line, a 65th present path, one frame over 2048 bytes, more than 32 queued frames, or a body write or flush that does not finish in 5 seconds writes `event: reset` if that write itself finishes inside the same 5 seconds, then ends. The set is not truncated. The client discards it and opens a new stream for a new snapshot. The 5 second deadline is per write. The 15 second comment does not count as progress for a stuck data write.

The generation ends on token `exp`, edge drain, pooled relay-session death, client disconnect, or read-side EOF. HTTP/1 GET has no request body; closing the connection or the read returning EOF is the half-close. Cancellation is a watch on this response, not the SDP ticket flush. It stays after the headers and the first flush, and it aborts a write blocked in the HTTP/1 adapter. Other media sessions on the same pool stay up. A new roster read after drain uses the same refusal as other admissions.

The room client, after acceptance, reads this with `fetch` and the admitting bearer. It parses the bytes itself. The parser is incremental, holds at most 64 KiB, accepts CRLF and LF, and ignores a line that starts with `:`. A frame ends at a blank line. Invalid UTF-8 or a frame past the buffer resets that generation. The response is `200`, `content-type: text/event-stream; charset=utf-8`, and `cache-control: no-store`. `access-control-allow-methods` includes `GET`. An `Origin` header is reflected only when it is on the existing explicit edge origin list (the default remains `http://{Host}` of the edge request). The value `*` is not sent. `vary: origin` is set when an origin is reflected.

A reconnect, a non-200, or `event: reset` discards the local set. Bytes from an older generation are ignored, including a fetch or retry that generation started. Nothing is applied until the new stream's snapshot. For each suffix that becomes present, the client calls the existing `/admit` for that broadcast before `new RTCPeerConnection`.

## Not chosen

A new relay protocol, a second QUIC session per viewer, a polled `GET /roster/<room>`, or listing hidden announcements. Those either widen what a token can see or repeat the spike's one-shot poll.

## Settled on the pinned session

- `roster-scope` (`8759b6e7`) — a locally populated absolute origin, scoped at the full root, reports suffixes and hides a dot segment only below the pattern head. Replacement is not a leave. That is not the pooled dial path.
- `pooled-namespace` — the relay-shaped session reports `alice/cam` and `bob/cam` on the client origin. `scope` of that origin at the full root is empty. `alice/**` omits `bob/cam` and the sibling. A server scope of `alice/.hidden/**` lists `alice/.hidden` with `with_hidden` left off; this session's publisher did not copy that name onto the client origin. The every-segment filter still drops it, so the roster does not depend on that publisher omission. `canonical_broadcast`'s decode turns `alice/%63am` into `alice/cam`, and that decoded name would pass a later check. The roster rule rejects the encoded string and any name with a byte below `0x20` before decoding. JSON `data` keeps a newline inside one field.

## Not chosen, with a reason

- Stripping the full root a second time. The wire suffix is already relative. Stripping it again yields an empty roster.
- Truncating at 64 paths. A viewer would treat the remainder as absent. Ending and requiring a new snapshot is reversible: the next stream can raise the cap without a client migration.
- Patching the moq-net replay buffer in this change. The cutoff is one second and then no snapshot. A later pin can bound the vendor buffer without changing the event names.
- Using `EventSource`. It cannot send the bearer or `x-mjolnir-root`.
- Treating publish-only as an empty roster. That would look like a quiet room. Unauthorized is the same answer media admission already gives.
