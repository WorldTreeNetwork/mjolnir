# Root accounting core re-review

Verdict: **send back — R5a remains blocking; R5b accepted**. Core stage only, not full metering acceptance.

Reviewed exact `70177c9d52f1c24f3302d7fb28d2420e5cdf4b8e`, following review `54230d1606b8c749cd4bd480303d44d1d8f456d8` of `7567f925`. Fresh user-designated review sub-agent, no delegates. R1–R4 remain accepted; no regression in their unchanged carry/build files was found. `mjolnir-rurh.4` stays open. No product fixes, pin changes, export, enforcement attachment, closure or deployment.

## Remaining blocker

### R5a — P2: inactive-root replacement discards previously accounted bytes

`native/mjolnir_relay/src/owner_book.rs:687–698` overwrites the selected inactive slot with zero ingress/egress counters without transferring its existing counters into `row.retained`. `prepare_note` correctly routes subsequent observations of the old generation into retained accounting, but only those subsequent deltas survive. The owner's totals remain correct; the sum of remembered and retained root accounting loses bytes.

Two independent correctness probes against the exact source failed:

- Fill all 64 slots with active roots. Reserve ingress `[200,300)` on A; settle the first 40 bytes; close A and open B in its slot. Repeat the observed 40-byte prefix, then observe the full 100-byte prefix. Owner settled is 100, B is zero, but retained settled is **60 instead of 100**. The pre-replacement 40 bytes are lost; the repeated prefix correctly adds nothing.
- On A, in each direction, reserve 100, settle 40 and release 60; then reserve another 100, settle 40 and park 60. Close A and replace it under 64-slot pressure. Expected retained ingress and egress each contain `{settled: 80, released: 60, parked: 60}`; both are all zero. Owner conservation still holds.

The shipped `root_bytes_stay_on_the_capturing_generation` test exercises replacement but only asserts the late retained release, not the prior settled/released totals that replacement erased. Its passing result does not establish aggregate root conservation.

Required repair: before replacing an inactive slot, checked-add all six completed byte fields into the bounded retained aggregate, preflight those adds with generation/collapse updates, then commit the transfer and replacement atomically. Move those prior totals exactly once. Late observations must continue adding only their newly observed delta to retained accounting, never to the replacement. Add assertions for root-plus-retained conservation across repeated replacement, partial 40/60 settlement, release and park in both directions, and atomic refusal on retained-transfer overflow. This is the existing R5a requirement, not an export request.

## Accepted R5b and verification

- Root leases include process generation, account, root generation and unique per-incarnation lease id. Close removes that lease once. Duplicate closes do not consume another open, and old-incarnation/restart handles cannot decrement a live replacement.
- Identity storage is a vector of active leases capped at 64 per root, not historical ids. Independent probing filled the cap, checked the 65th open refused without changing the 64 active references, closed one twice, reopened with a distinct id, and ran 10,000 open/close cycles while another lease remained live. Vector length returned to one and capacity remained at most 64. Slot replacement, same-name reopen and restart stale closes all preserved the new active count.
- An independent boundary probe seeded lease-id exhaustion and verified open refusal left the active count unchanged. It also seeded root settled/released/parked field exhaustion: settlement, release (with a later refill time) and retirement all returned Overflow without changing owner totals, residue, refill timestamp, receipt/count/byte state or parked count. Source checks show root-generation and collapse increments are preflighted; a fresh replacement lease starts at one and cannot hit the cap or overflow.
- Receipt binding captures a live root generation or explicit collapsed disposition. Settlement, release and park preflight the target arithmetic before owner mutation. Matching generations receive their own directional changes; absent generations and collapsed receipts route to the single retained aggregate. These paths are correct apart from the missing transfer at replacement described above.
- All **14 shipped tests passed**. Four independent probes yielded **two passes and two failures**, the latter asserting the expected conservation behavior above: combined run **16 passed, 2 failed, 0.84s**. Harness used the complete unchanged target source and exact dependency-free Mode/Limits/positive/owner_cap definitions extracted from admission.rs, compiled with `rustc --test --edition=2021` and run serially. This is isolated source testing, not full dependency compilation or exhaustive concurrency proof.
- Default-off and fail-closed owner_book phase test passed. `mint_iroh`, dependency carry, lock, runtime patch, and vendor files are unchanged from the previously reviewed target. Prior accepted carry and partial-settlement evidence remains accepted. No Framework slot, heavy build, wire matrix, runtime load or export verification was used. Builder's reported 14-pass/0.97s run is corroborating evidence only.

Temporary harness, probes, source and output: `/var/folders/2n/bmf28cr51l7456rv53ckjv7m0000gn/T/mj-review70177-4dokdcpi`. The two failing probes intentionally express required behavior, rather than asserting the defect as success. Only this review document and an additive comment on the existing bead are authored; other files and stashes are preserved.
