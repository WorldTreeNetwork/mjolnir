# Independent hook probe evidence

Reviewed contract: `8c8ebe42842c7d306c1840a6446ed136982c58df`. Dependency: `4a6f522483168ace392718d68b58a402533c897d`.

Public check rerun:

```text
cargo check --offline --locked --manifest-path openspec/changes/add-relay-metering/spikes/hook-probe/Cargo.toml --target-dir /tmp/mjolnir-meter-review-target
exit 0
Finished `dev` profile [unoptimized + debuginfo] target(s) in 13.77s
```

Negative probe source (temporary file, no dependency edits):

```rust
fn main() {
 let _ = std::any::type_name::<moq_net::stats::Meter>();
 let _ = std::any::type_name::<moq_net::stats::Scope>();
 let _ = std::any::type_name::<moq_net::stats::Delivery>();
 let _ = moq_net::stats::Delivery::new(Default::default());
}
```

Invoked rustc with `--edition=2021 --emit=metadata`, `--extern moq_net=<built libmoq_net rmeta>`, and `-L dependency=/tmp/mjolnir-meter-review-target/debug/deps`. Exit 1; actual stderr:

```text
error[E0603]: struct `Meter` is private
    --> /tmp/mjolnir-meter-review-private.rs:2:48
     |
   2 |  let _ = std::any::type_name::<moq_net::stats::Meter>();
     |                                                ^^^^^ private struct
     |
note: the struct `Meter` is defined here
    --> /Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/rs/moq-net/src/stats.rs:1782:1
     |
1782 | pub(crate) struct Meter {
     | ^^^^^^^^^^^^^^^^^^^^^^^

error[E0603]: struct `Scope` is private
    --> /tmp/mjolnir-meter-review-private.rs:3:48
     |
   3 |  let _ = std::any::type_name::<moq_net::stats::Scope>();
     |                                                ^^^^^ private struct
     |
note: the struct `Scope` is defined here
    --> /Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/rs/moq-net/src/stats.rs:1989:1
     |
1989 | pub(crate) struct Scope {
     | ^^^^^^^^^^^^^^^^^^^^^^^

error[E0603]: struct `Delivery` is private
    --> /tmp/mjolnir-meter-review-private.rs:4:48
     |
   4 |  let _ = std::any::type_name::<moq_net::stats::Delivery>();
     |                                                ^^^^^^^^ private struct
     |
note: the struct `Delivery` is defined here
    --> /Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/rs/moq-net/src/stats.rs:1893:1
     |
1893 | pub(crate) struct Delivery {
     | ^^^^^^^^^^^^^^^^^^^^^^^^^^

error[E0603]: struct `Delivery` is private
    --> /tmp/mjolnir-meter-review-private.rs:5:26
     |
   5 |  let _ = moq_net::stats::Delivery::new(Default::default());
     |                          ^^^^^^^^ private struct
     |
note: the struct `Delivery` is defined here
    --> /Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/rs/moq-net/src/stats.rs:1893:1
     |
1893 | pub(crate) struct Delivery {
     | ^^^^^^^^^^^^^^^^^^^^^^^^^^

error[E0624]: associated function `new` is private
    --> /tmp/mjolnir-meter-review-private.rs:5:36
     |
   5 |  let _ = moq_net::stats::Delivery::new(Default::default());
     |                                    ^^^ private associated function
     |
    ::: /Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/rs/moq-net/src/stats.rs:1903:2
     |
1903 |     pub(crate) fn new(meter: Meter) -> Self {
     |     --------------------------------------- private associated function defined here

error: aborting due to 5 previous errors

Some errors have detailed explanations: E0603, E0624.
For more information about an error, try `rustc --explain E0603`.
```

These results prove public API visibility, not payload enforcement or lifecycle correctness.
