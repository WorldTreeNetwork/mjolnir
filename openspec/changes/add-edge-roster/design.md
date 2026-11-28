# add-edge-roster

## What already exists

`Edge::router` on `4bd94d1d` serves `/admit`, `/whip/{*path}`, `/whep/{*path}`, and `/session/{id}`. `admit_identity` requires a bearer, `x-mjolnir-root` equal to the assessed grant root (`t/<owner>/~open/<room>`), and an open room. `open_room` rejects every other root shape.

`moq_session::dial` already does `subscribe.consume().with_hidden(true).announced()` and holds that consumer so catalogs stay visible. Vendor `Consumer::announced` (`moq-net` pin `4a6f522`, `origin.rs`) replays current paths and then live changes. A path stays present across instance replacement only for local cursor coalescing inside one relay process. A moq-lite-06 `RouteKind::Restart` is a real absent followed by present, and a client may drop and re-admit that path in the same generation. That is churn, not continuity of the peer connection. `AnnounceEvent::Present` and `Absent` are the join and leave signals. `Unavailable` and `Available` are not membership changes. Dot segments stay hidden unless `with_hidden(true)`.

The spike's `GET /roster/<room>` was a 700 ms poll in a throwaway harness. The current binary does not serve it.

## Smallest mechanism

`GET /roster` with the same bearer and `x-mjolnir-root` as media. No room slug in the URL. Call `admit_identity` only. There is no broadcast argument.

On success, reserve one of four roster slots for this token, counting a slot that is still being set up. The fifth reservation is the existing service-unavailable status and sends no body. Then take one extra ref on that token's current pool generation. The reservation and the ref are one generation. Each is released exactly once when that generation ends, including a failure before the first byte.

Read `subscribe.consume().announced()` on that pooled subscriber origin. Do not call `scope` with the full grant root. Do not call `with_hidden(true)` on this consumer. The dial watch that already uses `with_hidden(true)` stays as it is and is not the roster cursor.

`moq_session::dial` stores announcements on a fresh subscriber origin. The relay scopes its own publisher origin to `token.root` before the session, and the publisher puts that scoped prefix on the wire. The client joins it to an empty announce-interest prefix. The name on the pooled origin is already the broadcast suffix (`alice/cam`), not `t/<owner>/~open/<room>/alice/cam`. A second `scope(full root)` on that origin matches nothing. Spike `pooled-namespace` (memory `Server`/`Client` on moq-net `4a6f522`, same `with_publisher(scope(root, patterns))` install) is the evidence. `roster-scope` (`8759b6e7`) remains the synthetic absolute-origin result and is not this mapping.

One `AnnounceConsumer` covers the initial read and the live read. The roster is offered only when the pooled session negotiated a counted initial set: `moq-lite-05` or `moq-lite-06`. Any other version is refused before a snapshot. Sync is the immediate peer. Apply `Present`, `Absent`, and `Offline` into a set until `poll_synced` is ready on that open cursor, or until one second has passed. `Unavailable` and `Available` do not change the set. A local origin cursor that keeps one suffix present across instances does not emit a leave for that coalescing; the synthetic spike `roster-scope` (`finding.md`, `replacement-while-covered events=[]`) is that result and stays historical. It is not the moq-lite-06 wire. `RouteKind::Restart` on pin `4a6f522` (`moq-net` `tests/integration/instance.rs`, `next_hop_lost` for `moq-lite-06`) mints a new instance and this relay's HTTP roster forwards `absent` then `present` for the same suffix, including when a higher-priority explicit instance is installed while the old route is still announced (`tests/roster_http.rs`, `same_path_replacement_is_the_relay_restart`). The edge does not debounce that pair. A roster client may remove and re-admit the path and recovers on the new `present` in the current generation. That is churn, not seamless continuity. The original no-leave acceptance is not claimed for this wire. A temporarily empty queue is not sync. `poll_synced` ready on a closed, dead, expired, or stale cursor is not a snapshot. Before status 200 the edge rechecks that the cursor is open, the token is unexpired, the relay session is alive, and the generation still matches. If the counted set is still incomplete at one second, the edge refuses with the service-unavailable status and writes no snapshot and no status 200. The vendor cursor's replay buffer (`origin.rs` routes, pin `4a6f522`) is unbounded and is separate from every application cap below, including while the HTTP sink is stalled. A flood can still allocate inside moq-net until the cutoff.

When sync is ready on that open cursor, write `event: snapshot` and then live `event: present` and `event: absent` from later events on that same cursor. `data` is JSON from `serde_json`: a sorted unique array for the snapshot, one JSON string for a change. A comment line (`:`) every 15 seconds is the heartbeat and does not count as progress for a stuck data write. One second after status 200 means observe-to-enqueue while the stream can take another frame. It is not a guarantee that the socket has accepted the bytes.

A suffix is kept only when `grant_matches` says the token may subscribe to it and every check below holds. The announced characters are the name, including a dot inside a segment and valid UTF-8. Do not percent-decode. `canonical_broadcast` decodes once, so `alice/%63am` becomes `alice/cam`; the roster must not call it.

- No `%`, `\`, or control character.
- Each segment is non-empty, is not `.` or `..`, and does not start with `.`.
- The full path, grant root plus suffix, is at most 4096 bytes and 32 segments. Those are the existing admission bounds. There is no separate ASCII alphabet and no 512-byte suffix cap.

A dot-leading segment is dropped even when the subscribe pattern's literal head is that segment. On this pin, `scope(root, alice/.hidden/**)` lists `alice/.hidden` while `with_hidden` is off. The session under test did not forward that name to the client origin. The filter removes it in either place. A sibling root does not appear, because the relay never forwarded it. A narrow subscribe pattern lists only the suffixes it matches. The token root is still the full open room, and `x-mjolnir-root` must equal it. `open_room` is unchanged. A token with no subscribe overlap of that root is refused with the unauthorized admission status. Publish permission does not widen the roster. An overlapping subscribe grant that currently matches nothing, on an open synced cursor, is a snapshot of `[]`.

Exact encoded sizes are checked before enqueue. An initial set of 65 members, or snapshot JSON over 512 KiB, refuses before status 200. There is no partial authority. One delta's JSON is at most 8194 bytes. Eight kibibytes is 8192, and one 4096-byte suffix of quotes encodes to `2 * 4096 + 2 = 8194`, so 8192 would drop a legal suffix. The parser holds 512 KiB plus 1024 bytes of framing (`525312`). After the status line the live queue is 32 frames and 256 KiB. The snapshot is one separate in-flight frame up to 512 KiB of JSON plus at most 27 bytes of SSE framing and is not one of the 32 and not part of the 256 KiB. `64 * 8194 + 63 + 2 = 524481`, which is over `512 * 1024 = 524288`, so the member cap does not imply the byte cap. `32 * 8194 = 262208`, which is over 256 KiB, so the byte cap binds before 32 maximum deltas. The frame cap still limits small deltas. A frame that would break either queue bound is not enqueued. The set is not truncated. Five seconds runs from that frame's enqueue through the entire write and flush. A partial write does not restart it. The same five seconds is the maximum age of a queued frame. On timeout or overflow the edge writes `event: reset` only when that write is immediately writable, then ends. There is no further five seconds.

The generation ends on token `exp`, edge drain, pooled relay-session death, client disconnect, or underlying TCP read EOF. Completion of the empty GET body does not end the stream. Cancellation is a watch on this response, not the SDP ticket flush. It stays after the headers and the first flush, and it aborts a write blocked in the HTTP/1 adapter. Other media sessions on the same pool stay up. A new roster read after drain uses the same refusal as other admissions.

The room client, after acceptance, reads this with `fetch` and the admitting bearer. It parses the bytes itself. The parser is incremental, holds at most 512 KiB plus 1024 bytes of framing, accepts CRLF and LF, and ignores a line that starts with `:`. A frame ends at a blank line. Invalid or truncated UTF-8, a frame past the buffer, reset, a non-200, EOF, or a read error makes that generation not current immediately. The response is `200`, `content-type: text/event-stream; charset=utf-8`, and `cache-control: no-store`. `access-control-allow-methods` includes `GET`. An `Origin` header is reflected only when it is on the existing explicit edge origin list (the default remains `http://{Host}` of the edge request). The value `*` is not sent. `vary: origin` is set when an origin is reflected.

Bytes from an older generation are ignored. A reconnect tries three times, at 200 ms, 400 ms, and 800 ms, and stops at token expiry. Nothing is applied until the new stream's snapshot. That snapshot removes a suffix the previous one had. A peer connection this roster generation created is closed when its suffix is gone. A peer connection created from an invitation stays up. For each suffix that becomes present, the client calls the existing `/admit` for that broadcast before `new RTCPeerConnection`.

## Not chosen

A new relay protocol, a second QUIC session per viewer, a polled `GET /roster/<room>`, or listing hidden announcements. Those either widen what a token can see or repeat the spike's one-shot poll.

## Settled on the pinned session

- `roster-scope` (`8759b6e7`) — a locally populated absolute origin, scoped at the full root, reports suffixes and hides a dot segment only below the pattern head. Replacement is not a leave. That is not the pooled dial path.
- `pooled-namespace` — the relay-shaped session reports `alice/cam` and `bob/cam` on the client origin. `scope` of that origin at the full root is empty. `alice/**` omits `bob/cam` and the sibling. A server scope of `alice/.hidden/**` lists `alice/.hidden` with `with_hidden` left off; this session's publisher did not copy that name onto the client origin. The every-segment filter still drops it. `alice/%63am` decodes to `alice/cam`, which would then be kept; the encoded spelling is dropped. `alice/cam.main` and `alice/cäm` are kept. A suffix that pushes the full path past 4096 bytes is dropped.
- Lite06 cold cursor, same fixture — `poll_synced` is false until the roster cursor reads its initial events, then true, and the cursor is not closed. Names stay relative. `alice/**` yields only `alice/cam`. An empty peer set syncs with zero events. A session whose announce messages are still two seconds out is unsynced and not closed after one second. After the sessions are dropped, `poll_synced` is ready and the cursor is closed, which is not a snapshot.

## Orchestrator decisions (second send-back)

Recorded here and in `steer.md`. Reversible inside this change, before any route exists.

- Keep gateway path identity. Do not add an ASCII or 512-byte roster alphabet.
- Exclude dot-leading segments, controls, and encoded aliases so the wire spelling stays the name.
- Keep the 4096-byte and 32-segment full-path bounds.
- Snapshot JSON 512 KiB and 64 members, checked before status 200. Delta JSON 8194 bytes, because 8192 cannot hold one maximum escaped suffix.
- Parser 512 KiB plus 1024 bytes of framing.
- Queue 32 frames and 256 KiB, snapshot held separately up to 512 KiB of JSON plus at most 27 bytes of SSE framing.
- One second means observe-to-enqueue on a healthy stream. Five seconds runs from enqueue through the whole write and flush, and is also the queue age. Reset is best-effort only when immediately writable, then the stream ends, with no second grace period.
- TCP read EOF ends the stream. An empty GET body completing does not.
- The vendor replay buffer stays unbounded and is not the application cap.

## Not chosen, with a reason

- Stripping the full root a second time. The wire suffix is already relative. Stripping it again yields an empty roster.
- Truncating at 64 paths. A viewer would treat the remainder as absent. Ending and requiring a new snapshot is reversible: the next stream can raise the cap without a client migration.
- Patching the moq-net replay buffer in this change. The cutoff is one second and then no snapshot. A later pin can bound the vendor buffer without changing the event names.
- Using `EventSource`. It cannot send the bearer or `x-mjolnir-root`.
- Treating publish-only as an empty roster. That would look like a quiet room. Unauthorized is the same answer media admission already gives.

## Final membership, framing and client ownership rules

The retained membership cap is 64 during initial collection AND live updates. Check it before inserting each new distinct path. Initial overflow refuses before 200; live overflow invalidates/ends before applying that addition, with only an immediately writable best-effort reset. Never truncate. Check encoded snapshot size while collecting as well as before serialization.

Snapshot JSON is at most 524288 bytes; the single in-flight snapshot additionally allows at most 27 framing bytes (LF framing adds 24). Live queue accounting includes complete SSE-framed bytes: queued_bytes + candidate_frame_bytes <= 262144 and retained_frames + 1 <= 32. A dequeued but unflushed live frame remains charged until successful flush or cancellation. The 8194-byte delta JSON bound is independent of its framing. All absolute deadlines run through flush unchanged.

The client rejects malformed JSON, wrong event/data shapes, unknown events, duplicate initial snapshots and deltas before snapshot. Snapshot is an array of unique eligible strings of at most 64 members; present/absent is one eligible string. Validate a whole frame/snapshot before applying any of it. Reset, malformed/truncated input, EOF and errors immediately invalidate roster authority; reconnect starts a new roster generation and awaits its first valid snapshot. Snapshot replacement reconciles removals and preserves invitation-owned peers.

Every asynchronous fetch, retry, admission result, peer creation/completion and cleanup checks its owning room generation AND roster generation/attempt before creating, replacing or closing a peer. Retired callbacks cannot alter replacement peers. Cleanup retains explicit ownership of the old resource and never resolves a new resource merely by reused path. These guards cover already-launched work, not only old bytes.
