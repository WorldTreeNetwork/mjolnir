# add-edge-roster

## What already exists

`Edge::router` on `4bd94d1d` serves `/admit`, `/whip/{*path}`, `/whep/{*path}`, and `/session/{id}`. `admit_identity` requires a bearer, `x-mjolnir-root` equal to the assessed grant root (`t/<owner>/~open/<room>`), and an open room. `open_room` rejects every other root shape.

`moq_session::dial` already does `subscribe.consume().with_hidden(true).announced()` and holds that consumer so catalogs stay visible. Vendor `Consumer::announced` (`moq-net` pin `4a6f522`, `origin.rs`) replays current paths and then live changes. A path stays present across instance replacement. `AnnounceEvent::Present` and `Absent` are the join and leave signals. `Unavailable` and `Available` are not membership changes. Dot segments stay hidden unless `with_hidden(true)`.

The spike's `GET /roster/<room>` was a 700 ms poll in a throwaway harness. The current binary does not serve it.

## Smallest mechanism

`GET /roster` with the same bearer and `x-mjolnir-root` as media. No room slug in the URL. Call `admit_identity` only. There is no broadcast argument.

On success, take one more ref on that token's current pool generation and read `subscribe.consume().scope(root, subscribe patterns).announced()` **without** `with_hidden`. Dropping the consumer drops the ref the same way a session ends.

Map events:

- Replay `Present` paths into one `event: snapshot` whose `data` is a JSON array of canonical suffixes, sorted, unique.
- Later `Present` → `event: present` and `data` is one suffix.
- `Absent` and `Offline` → `event: absent`.
- Ignore `Unavailable`, `Available`, and instance-only updates. A replacement of the same path is not a leave.
- A suffix is the announced path with the grant root and one slash removed. It must pass `canonical_broadcast` against that root and `grant_matches` for subscribe. Anything else is dropped, including a sibling root, a protected or hidden segment, and a path the token cannot subscribe.

Bounds: at most 64 present paths and 4 concurrent roster streams per token. Over either limit, refuse the new stream with the existing service-unavailable status and do not send a partial snapshot. A 15 s comment line keeps the response alive. The stream ends on token `exp`, edge drain, relay-session death, or client cancel. New roster reads after drain use the same refusal as other admissions.

The room client, after acceptance, reads this with `fetch` and the admitting bearer. It parses the event stream itself.

## Not chosen

A new relay protocol, a second QUIC session per viewer, a polled `GET /roster/<room>`, or listing hidden announcements. Those either widen what a token can see or repeat the spike's one-shot poll.

## Unverified hypotheses

- `roster-scope` — claim: `consume().scope(full grant root)` yields suffixes relative to that root and hides dot segments when `with_hidden` is off. Confidence: medium, from the vendor tests `announced_lists_full_names_in_replay_and_live_changes` and `announced_keeps_lifecycle_and_filters_before_rerooting` on pin `4a6f522`. Verification: one edge test that announces `t/<owner>/~open/r1/alice/cam`, a sibling root, and `alice/.hidden` on the test origin and asserts the SSE bytes. Synthesis: if the scope returns full paths instead of suffixes, strip the root in the mapper; do not change the wire format.
