# Fresh narrow review of 7b15454a: post-reserve model abort

**ACCEPT the reachable post-reserve write_frame abort/refund row at the local model seam.** No source repair requested. Keep `mjolnir-rurh.4` open. This does not accept full feasibility, production carry, pin movement, closure or deployment.

Exact target: `7b15454a353303df1cbdfdf47e9506ebf6dff102`. Fresh review sub-agent, no children. Read repository/OpenSpec instructions, bd prime, `.4`, prior narrow reviews and the finite evidence index. Changes are this review, the index disposition and a bead comment. Source bounds below refer to `rs/moq-net/src/` in the independently reconstructed postimage.

## Actual model path and lock order

`hook_spike.rs:1719–1740` creates a real observer-tagged broadcast/track/group, arms a clone of its Handle, and calls `group::Producer::write_frame` with eight 0xA1 bytes. `model/group.rs:1798–1837` reads the open state, computes range 0 and size 8, and drops group state, track guard and ModelHold before reserve. No synthetic failed-chunk switch or replacement write implementation participates.

`AbortTrace::reserve` (`hook_spike.rs:1674–1682`) first calls the existing Ledger reserve. `Accounts::open` (`1012–1030`) subtracts credit and opens the identified permit under its book mutex; that guard ends when open returns. Ledger clears its IN_HOOK guard before returning (`1192–1203`). The trace push finishes, and the arm mutex is released at the end of the take statement, before Handle::abort(Error::Cancel). Thus the callback enters model abort with neither account, trace, arm nor pre-existing model/track locks held. Abort necessarily acquires its own group lock; this is not a claim that model mutation is lock-free.

`Handle::abort` (`model/group.rs:2605`) calls close_aborted (`2879`), which uses commit_abort (`2884–2936`) to set Aborted(Cancel), release model cache state and close the state channel. This path does not call Reserve or Quota/refuse, so it is not a reentrant quota-abort callback. The account re-entry guard being clear is corroborated by source ordering, not treated as a general permission for recursive quota callbacks.

On return, write_frame enters its existing production relock error arm (`1838–1845`). `modify` (`1482–1486`) preserves the aborted outcome error. The arm drops ModelHold, releases the original mutable permit for size 8, and returns Cancel before canonicalize (`1862`), model store (`1871`) or meter commit (`1893`). The changed-index/finished conditional after a successful relock is not reached or raced. The producer remains non-Clone; no next_index race proof is claimed.

## Accounting and positive control

Meter reserve validates issuer/account/range/flow/length (`stats.rs:3109–3122`). Release forwards the same permit through identity validation and consumes its remainder as a Notice (`3124–3156`; `Permit::notice`, `1710–1719`). The ledger applies that Notice to the matching live receipt and retires the exhausted observation (`hook_spike.rs:1307–1351`). The fixture only forwards these callbacks; it never manually refunds, settles, refills or edits the book.

Exact trace assertions require one ingress reserve `(0,8)` and one release `(0,8)`, with no commit, settle or park. Book assertions require committed 0, settled 0, released 8, debt 0, residue 64 and active 0, plus conservation. The second write (`hook_spike.rs:1742–1749`) returns Cancel at the initial modify, before reserve; the reserve/release vectors remain identical and the book gains no extra credit.

The reader check (`1751–1764`) rejects an observed stored frame and an open frame. It permits a missing/hidden group, empty completed group or read error; it is not a universal subscriber-delivery assertion. The stronger no-store conclusion for this write follows from the early return before construction/canonicalization/store in the source.

Owner B (`1766–1785`) uses an independent ledger and model group. It reserves and commits four 0x77 bytes at range 0, releases zero, leaves debt/settled zero and residue 4, and satisfies conservation. Owner A still has committed 0 and released 8. This is a subsequent independent-book positive, not concurrent traffic or newly verified authenticated-owner composition.

## Verification and evidence limits

Archived upstream `4a6f522483168ace392718d68b58a402533c897d` from the local cargo git database into a fresh temporary directory. Read each patch from the exact target and compared it with the working file. All first 27 patches match `007e714d` byte-for-byte, including partial-fetch SHA-256 `9687184fc82b7a6b37ac73363150bc3e0721fead647a7044858d88c16caa3e06`. The new patch matches SHA-256 `8303b4d8b70dd16c32786146c58e357b9d4a6af09802f1bcc06ce849faac4b62`.

Applied all 28 with `patch --batch --fuzz=0`, with no offsets, fuzz or rejects. Frozen order and strip levels are in [reviewed6638ea](reviewed6638ea.md); append post-reserve-abort with `-p1`. The new patch changes only hook_spike, the feature-gated binary declaration and its three-line entry point; that binary calls only post_reserve_abort. Independent checks were exact bytes, clean application and source tracing. Documentation passes `git diff --check`.

Runtime remains builder-reported: Framework, rustc 1.98.1, one offline cargo job, RUSTUP_TOOLCHAIN unset, target `/tmp/moq-hook-target`; `2026-12-01T07:27:17Z–07:27:27Z` CARGO_STATUS=0, printed `post-reserve-abort reserved=8 released=8 committed=0 debt=0 second_before_reserve=1 other_committed=4 other_released=0`. Command: `cargo run --offline --features hook-spike -p moq-net --bin post_reserve_abort`. This is an assertion-bearing binary run, not a test count. Logs/build inputs were not independently authenticated or rerun. No heavy build, remote runtime or dependency download was performed by this reviewer.

## Disposition

At the target commit the index says landed under Still open; landing alone was not review acceptance. This verdict now discharges that one local-model abort/refund row and moves it into the accepted section with this review link. No FETCH, WebTransport SETUP, scheduler race, general Quota reentry or next_index movement is proved here. Canonical size-conflict refund remains separately accepted.

Negotiated datagram failure/size rejection composed with verified owner accounting and unaffected traffic, Iroh payload weak-abort, remaining profile obligations, bounded export/debt retention and enforcement remain separate open work on `.4`. Preserve existing accepted proofs; no new exhaustive matrix. All frozen patches and the production source pin remain unchanged.
