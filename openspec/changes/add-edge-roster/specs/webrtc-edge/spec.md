## ADDED Requirements

### Requirement: Authorized roster stream

The edge SHALL expose `GET /roster` for an open-room token. The request SHALL carry the same bearer and `x-mjolnir-root` as media admission. The edge SHALL accept it only when `admit_identity` accepts that pair, the root is the token's full grant root, and the token's subscribe patterns overlap that root. The response SHALL be status 200, `content-type: text/event-stream; charset=utf-8`, and `cache-control: no-store`. The edge SHALL reflect `Origin` only when it is on the existing explicit allowlist, SHALL include `GET` in `access-control-allow-methods`, and SHALL NOT send `*`. The edge SHALL read one `AnnounceConsumer` from the token's existing pooled subscriber origin and SHALL NOT open a second relay connection or scope that origin by the full grant root again.

#### Scenario: Snapshot and a change within one second

- GIVEN a token whose root is `t/<owner>/~open/r1` and an accepted roster stream
- WHEN `alice/cam` is announced under that root and later withdrawn
- THEN the stream has already sent `event: snapshot` with a JSON array of canonical suffixes
- AND it sends `event: present` with data `alice/cam` and then `event: absent` with data `alice/cam`
- AND the snapshot is written only after `poll_synced` on that same cursor, or the stream ends with no snapshot if sync has not happened within one second
- AND an `Absent` or `Offline` observed before that sync is applied to the snapshot
- AND each of those two later writes happens within one second of the edge observing that announcement event
- AND `data` values are JSON text, so a suffix that contains a newline stays inside one field

#### Scenario: Another root, a dot segment, and an alias are absent

- GIVEN the same stream
- WHEN a broadcast is announced under a different root, or any segment starts with `.` including a grant whose literal head is `alice/.hidden/**`, or the announced suffix contains `%` or a byte below `0x20`
- THEN the stream does not list that path in the snapshot or in a later event
- AND the edge does not percent-decode the suffix before that decision

#### Scenario: A narrow subscribe grant lists only its paths

- GIVEN a token whose root is the full open room and whose subscribe pattern is `alice/**`
- WHEN `alice/cam` and `bob/cam` are both announced
- THEN the snapshot lists `alice/cam` and does not list `bob/cam`

#### Scenario: Same path replacement is not a leave

- GIVEN `alice/cam` is present on the stream
- WHEN a new instance announces the same path and the previous instance ends
- THEN the stream does not emit `absent` while the path stays announced

#### Scenario: Refusal and cleanup

- GIVEN a missing bearer, a root that does not equal the grant, a non-open root, a token with no subscribe overlap, a drained edge, an expired token, or a fifth roster stream for that token including one that has not written headers yet
- WHEN a client requests `GET /roster`
- THEN the edge refuses with the same status it uses for that admission or capacity failure
- AND an accepted stream ends when the token expires, the edge drains, the pooled relay session dies, the client disconnects, or the request read returns EOF
- AND a body write or flush that does not finish within 5 seconds ends that stream
- AND the roster generation releases its pool ref and its stream slot exactly once
- AND a media session on the same pool is still running

#### Scenario: Overflow after the status line

- GIVEN an accepted stream that has already sent its snapshot
- WHEN a 65th path would become present, or one frame would exceed 2048 bytes, or more than 32 frames are queued
- THEN the stream sends `event: reset` and ends
- AND it does not omit the extra path and continue

#### Scenario: The client replaces a stale roster

- GIVEN the room client has applied a snapshot
- WHEN the stream resets, the response is not 200, or the client opens the stream again
- THEN that generation's later bytes are ignored
- AND the next applied set is the snapshot from a new stream
- AND the client calls `/admit` for a suffix before it creates a peer connection for that suffix
