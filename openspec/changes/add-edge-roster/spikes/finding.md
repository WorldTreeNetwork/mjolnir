# roster-scope

Pin `moq-net` / `moq-tokio` `4a6f52248`. Local `cargo run` of `spikes/roster-scope`. No edge route, no page, no contract edit. Not run on Framework.

`consume().scope("t/owner/~open/r1", Pattern::all()).announced()` reports `root=t/owner/~open/r1` and suffixes under that root.

| Case | Result |
| --- | --- |
| Idle | no events |
| `t/owner/~open/r1/alice/cam`, `.../alice/.hidden`, and `t/other/~open/r2/bob/cam` | only `present alice/cam` |
| Same root with `with_hidden(true)` | `present alice/.hidden` and `present alice/cam` |
| Scope `t/other/~open/r2` | `present bob/cam` |
| Second instance of `carol/cam`, then drop the first | no event while either instance remains |
| Drop the last instance | `absent carol/cam` |

Recorded run:

```
root=t/owner/~open/r1
case=idle events=0
case=visible-hidden-sibling events=["present alice/cam"]
case=with-hidden events=["present alice/.hidden", "present alice/cam"]
case=sibling-grant events=["present bob/cam"]
case=replacement-start events=["present carol/cam"]
case=replacement-while-covered events=[]
case=replacement-last-end events=["absent carol/cam"]
roster-scope=pass
```

The mapper can use the announced prefix as the suffix. It must not call `with_hidden(true)`. A sibling root is a different scope, not a path to filter after the fact. Instance replacement does not look like a leave.

# pooled-namespace

Same pin, local `cargo run` of `spikes/pooled-namespace`. `kio` simulator, in-memory MoQ session (`moq-lite-07-wip`). No sockets and no Framework job. The server origin is scoped with `scope(token.root, patterns)` and installed with `Server::with_publisher`, which is the relay's subscriber handle. The client origin is a fresh `Producer::new`, as in `moq_session::dial`. Routes are held open for the session.

| Case | Result |
| --- | --- |
| Server scope `**` | `alice/cam`, `bob/cam`. Not `alice/.hidden`, not the sibling. |
| Client wire, same scope | the same two suffixes |
| `scope` that client origin at `t/owner/~open/r1` | empty |
| Server scope and client wire `alice/**` | `alice/cam` only |
| Server scope `alice/.hidden/**` | `alice/.hidden` without `with_hidden` |
| Client wire for that scope | empty in this session |
| Every-segment filter on that wire | empty |
| `percent_decode_once("alice/%63am")` | `alice/cam`, and that decoded name passes the suffix check |
| Suffix check on the encoded name, and on a name containing newlines | both dropped |
| Raw SSE `data` with those newlines | two frame breaks |
| `serde_json` string as `data` | one frame; the newlines stay inside the JSON string |

```
server-scope ** present alice/cam | present bob/cam
full-root-wire present alice/cam | present bob/cam
rescope-full-root empty
direct-relative present alice/cam | present bob/cam
server-scope alice/** present alice/cam
narrow-alice present alice/cam
server-scope alice/.hidden/** present alice/.hidden
literal-head empty
literal-head-every-segment empty
percent-decode alice/%63am -> alice/cam
accept-decoded kept
accept-literal dropped
accept-controls dropped
sse-raw-field-breaks 2
sse-json data: "alice/cam\n\nevent: present\ndata: bob/cam"\n\n
```

The pooled subscriber prefix is the suffix. A second full-root scope is empty. The every-segment filter is still required: the scoped origin lists a literal-head dot segment even though this publisher did not forward it.

The Lite07 lines above wait on a quiet interval. They are not `poll_synced` proof. The Lite06 run below is. The roster cursor is a separate `announced()` on the same origin. The dial watch stays retained with `with_hidden(true)`. `poll_synced` is `kio::Waiter::noop()`. The delayed case sets memory-transport latency to 2 seconds and does not probe. Identity checks use the gateway bounds: interior dots and UTF-8 stay, a full path over 4096 bytes is dropped, and the percent-encoded spelling is dropped.

```
accept-inner-dot kept
accept-utf8 kept
accept-over-4096 dropped
lite06-cold watch-retained true synced-before false
lite06-cold reads 2 synced-after true closed false present alice/cam | present bob/cam
lite06-relative true
lite06-narrow watch-retained true synced-before false
lite06-narrow reads 1 synced-after true closed false present alice/cam
lite06-narrow-only-alice true
lite06-empty watch-retained true synced-before false
lite06-empty reads 0 synced-after true closed false empty
lite06-empty-events 0
lite06-delayed synced-at-open false closed false
lite06-delayed synced-after-1s false closed false
lite06-closed synced true closed true
```
