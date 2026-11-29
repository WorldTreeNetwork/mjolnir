# Known-N relay fanout at moq `4a6f52248`

Superseded for datagram counts and the combined inventory by `combined-4a6f52248.md`. The patch path is the same file, regenerated.

Scratch only. Depends on the accepted permit patch `moq-4a6f52248-hook.patch` (`0707ff5a`) and the WebTransport setup patch `moq-4a6f52248-wt-setup.patch` (`de7fae33`). This patch is `moq-4a6f52248-fanout.patch`. It does not edit `connection.rs` or `tests/wt_setup.rs`. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged.

`observe::install` stores one `Reserve` book. `cluster::scope` then builds `Session::observer` for each admitted session instead of a registry row. The setup guard still reserves and drops its own slot. The test never calls `settle`. Ingress is the model `commit`. Egress is the wire writer's delivery.

Framework `dorje@100.121.90.25`, rustc 1.98.1, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, one job, offline:

```text
CARGO_TARGET_DIR=/tmp/moq-hook-target CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.98.1 \
  cargo +1.98.1 test -p moq-relay --test fanout --offline -- --test-threads=1 --nocapture
```

```text
test one_fetch_settles_egress_once ... fetch ingress={1: 32} egress={2: 32}
fetch cases=one_group_fetch
ok
test one_group_two_reader_sessions_settle_known_n ... fanout ingress={3: 32} egress={4: 32, 5: 32}
fanout book-alive ingress={3: 32} egress={4: 32, 5: 32}
fanout cases=known_n_two_sessions
ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.07s
```

`one_group_two_reader_sessions_settle_known_n`: one publisher session and two subscriber sessions, three separate connections on `t/fan/studio`, one 32-byte group. Account 3 committed ingress 32 once. Accounts 4 and 5 each settled egress 32. Those accounts are disjoint. While the sessions were up, this cluster's slot count for `fan` was 3. After the sessions dropped, the slot count was 0 and the book still showed the same totals.

`one_fetch_settles_egress_once`: one publisher and one fetch session, no live subscribe. Ingress account 1 committed 32. Fetch egress account 2 settled 32. The book still showed that after the sessions dropped. Account numbers start at 1 because this test ran first in the process.

Delegated datagrams were not run. A subscriber track has no datagram consumer; datagrams are a separate producer that rides a same-name stream subscription. That path was not executed.
