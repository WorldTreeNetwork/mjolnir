## ADDED Requirements

### Requirement: Authorized roster stream

The edge SHALL expose `GET /roster` for an open-room token. The request SHALL carry the same bearer and `x-mjolnir-root` as media admission. The edge SHALL accept it only when `admit_identity` accepts that pair and the root is the token's full grant root. The response SHALL be `text/event-stream`. The edge SHALL read announcements from the token's existing pooled relay session and SHALL NOT open a second relay connection for the roster.

#### Scenario: Snapshot and a change within one second

- GIVEN a token whose root is `t/<owner>/~open/r1` and an accepted roster stream
- WHEN `alice/cam` is announced under that root and later withdrawn
- THEN the stream has already sent `event: snapshot` with a JSON array of canonical suffixes
- AND it sends `event: present` with data `alice/cam` and then `event: absent` with data `alice/cam`
- AND each of those two writes happens within one second of the edge observing that announcement event

#### Scenario: Another root and hidden paths are absent

- GIVEN the same stream
- WHEN a broadcast is announced under a different root, or under this root with a hidden dot segment, or outside the token's subscribe grant
- THEN the stream does not list that path in the snapshot or in a later event

#### Scenario: Same path replacement is not a leave

- GIVEN `alice/cam` is present on the stream
- WHEN a new instance announces the same path and the previous instance ends
- THEN the stream does not emit `absent` while the path stays announced

#### Scenario: Refusal and cleanup

- GIVEN a missing bearer, a root that does not equal the grant, a non-open root, a drained edge, an expired token, a fifth concurrent roster stream for that token, or more than 64 present paths
- WHEN a client requests `GET /roster`
- THEN the edge refuses with the same status it uses for that admission or capacity failure
- AND an accepted stream ends when the token expires, the edge drains, or the pooled relay session dies
- AND the roster holds no pool ref after the response ends
