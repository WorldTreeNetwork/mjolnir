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
