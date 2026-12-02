# Root totals retention re-review

Verdict: **accept — R5a repaired; product core stage accepted**.

Reviewed exact `22946d50be6332f6dd90607493fb41d9d29d9e01`, following `5c4e5d08`'s review of `70177c9d`. Fresh user-designated review sub-agent; no delegates. R5b and R1–R4 remain accepted. This verdict does not accept enforcement attachment, export, or the full metering gate. `mjolnir-rurh.4` stays open.

## Findings

No blocking finding in this narrow repair.

- `FlowBytes::checked_merge` (owner_book.rs:172) checks settled, released and parked sums without mutating either operand. `Inner::open_root` (line 698) builds both directional retained totals before assigning retained, next_root_gen, rooms_collapsed or the replacement slot. Overflow in any of the six fields therefore leaves root metadata untouched. Generation and collapse increments are also preflighted. The subsequent first lease cannot fail its arithmetic/cap checks: a fresh slot has no leases and next_lease is one.
- Completed observations move once from the old slot into retained; replacement zeros that slot. Later observations retain only their newly observed delta through the unchanged captured-generation path. Repeated prefixes contribute zero. Subsequent replacements therefore cannot transfer the old totals again.
- Same-name opens use the existing lease path, preserving counters. Fresh empty slots merge zero counters. Active roots remain ineligible for replacement. Owner totals are not changed by moving the breakout counters.
- Only owner_book.rs changed since the previous review; previously accepted carry, pins, mint phase, and R5b lifetime behavior are unchanged.

## Independent verification

Compiled the entire exact owner_book.rs with the exact dependency-free Mode/Limits/positive/owner_cap definitions extracted from admission.rs, using `rustc --test --edition=2021`. **21 passed, 0 failed, 1.03s**, serial execution: 15 shipped tests and six independent probes.

The four prior reviewer probes were rerun unchanged, including both formerly failing conservation assertions. They now pass: settlement of 40 before replacement plus 60 afterward produces retained 100, and completed settlement/release/park counters survive in both directions. The lease lifetime and receipt-operation overflow probes also pass.

Two additional probes:

- Seeded each of the six retained fields at u64::MAX with a nonzero old-slot field. Every replacement returns Overflow. Retained counters, all roots' names/generations/counters/lease identities, next_root_gen, rooms_collapsed, process generation and owner totals match their pre-call snapshot. In particular, egress overflow does not partially commit the successful ingress merge.
- Exercised same-name and fresh-slot opens followed by three replacements containing completed settlement, release and park in both directions. Retained totals equal the accumulated expected counters after every replacement, replacement counters start at zero, and owner settled/released/parked totals equal the directional sums. Owner conservation holds throughout.

Harness, exact source, probes, build diagnostics and results: `/var/folders/2n/bmf28cr51l7456rv53ckjv7m0000gn/T/mj-review22946-t5b2scuy`.

This is isolated source verification, not full Cargo dependency compilation, runtime integration, load testing or export validation. No heavy Framework build was needed. Only this review document and an additive bead comment are authored; no source fix, pin change, task closure or deployment. Other files and stashes are preserved.
