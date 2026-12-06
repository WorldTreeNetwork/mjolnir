# Parent close-order repair after aa4da285

`sweep` now walks the subtree once to mark every scope closed, then separately
aborts/reaps tasks. An ancestor-triggered abort therefore cannot drop a child
owner before that child's close intent is visible. A child registered after its
parent is marked closed is already born closed under the existing child method.
JoinSets remain in shared state. Genuine unclosed-owner errors are not suppressed.

The new four-worker regression repeats the pre-child-close ownership shape up
to 10,000 times, checking joined, zero owned tasks, actual future destruction and
clean health. The local offline Tokio 1.54.1 crate used by the reviewer imports
the current scope.rs: all 12 tests pass (11 committed tests plus the reviewer's
adversarial reproduction). Runtime was 4.18 seconds. The unchanged prior timeout,
error retention, concurrent close and unclosed-owner tests remain green.

A private scratch copy reverts only the close/abort ordering to the reviewed old
implementation, retaining the new test. It exits 101 at iteration 338 with
`owner dropped without close`, after joined and live-task assertions passed.
That is the intended false-failure reproduction, not a new product failure.
Receipts: local-green.log and old-order-red.log. The scratch source used the
review crate's dependency cache; no Framework job or browser run occurred.
The original successful I2 binary/run identity is unchanged and is not extended
to this source repair. Fresh independent narrow review remains required.
