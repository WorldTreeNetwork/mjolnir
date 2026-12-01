# Product carry and OwnerBook core review

Verdict: **send back** for this stage.

Target: `e86c3007a7310674c5a5c0407ac2669529295808`. Fresh user-designated review sub-agent. Parent activation follows artifact acceptance `7fb9b922`; architecture baseline `eb88c59b`, runtime patch `0c1ed479`, runtime tree `414417c3`. Scope is dependency carry and default-off OwnerBook core. Enforcement attachment and export serialization/transport are later stages and are not findings. Keep `mjolnir-rurh.4` open. No product repair, deployment, publication, or node closure was performed.

## Findings

### R1 — P1: prepare the carry before existing build entrypoints resolve Cargo paths

`native/mjolnir_relay/Cargo.toml:48–67` introduces 19 required sibling path patches, but `scripts/build-native.sh:20–27` still runs Cargo without invoking `moq-carry.sh`. There is no other build-entrypoint reference to the new helper. The generated directory is ignored and absent in this checkout, as it will be in a fresh staged release.

Independent `cargo metadata --locked --offline --format-version 1 --manifest-path native/mjolnir_relay/Cargo.toml` exits 101 immediately: failed to load `hang`, failed to read `native/.moq-carry/rs/hang/Cargo.toml`, no such file. This is before compilation and affects default-off builds too. The prior Framework build had a manually prepared filesystem prerequisite that shipped build entrypoints do not supply. Run and validate preparation before Cargo resolves the manifest in every supported relay build path; a Rust build script would run too late.

### R2 — P1: verify consumed files and artifact hashes on the cached path

`native/mjolnir_relay/moq-carry.sh:48–55` accepts an existing checkout solely via `git write-tree`. That hashes the index, not the working files Cargo consumes. It also skips `reproduce.sh` and its patch hash check. The graph check compares historical JSON fields, not the current manifest/lock or consumed filesystem.

In a disposable repository-shaped directory, the actual helper freshly fetched the public base and produced exactly tree `414417c3c6e3499ff972e57ca99579f5d074ba0a`. Subsequent actual helper runs returned 0 and printed the same `MOQ_CARRY_TREE` after each of these manipulations: an unstaged `compile_error!` appended to `rs/moq-net/src/lib.rs`; an extra untracked Rust source file; a changed runtime patch; and removal of `rs/moq-net/src/lib.rs`. The first two were tested with the original patch. The missing-file probe also retained the changed patch. None of these touched the index.

The accepted artifact source gate already distinguishes index identity from consumed bytes and verifies materialization, including modes and symlinks. Preserve that property in the product path, including repeated builds, rather than treating `write-tree` as a consumed-source check. Recheck the actual patch/lock inputs as well as their recorded JSON values.

### R3 — P1: represent partial observed settlement and terminal remainder separately

`native/mjolnir_relay/src/owner_book.rs:308–353` requires observations to match the entire original `(start, len)`, then `settle` transfers all outstanding bytes and deletes the receipt. `outstanding` is never reduced while a receipt remains live. Thus reserve `[0,100)`, observe 40 bytes, then confirm reset of the other 60 cannot be recorded faithfully: `settle(...,0,40)` returns `Range`; `settle(...,0,100)` records 100 delivered and makes the remaining release stale. Releasing all 100 instead would refund the 40 delivered bytes; parking all 100 would lose the known settlement.

This is a core ledger defect against carry/design.md Conservation and the accepted partial-write/terminal-remainder contract, not a request to attach transport enforcement now. Add bounded, idempotent partial observation state so 40 settled plus 60 terminally released conserves 100, credits only 60, and rejects duplicate/overlapping settlement or release. A temporary public-API probe confirmed the existing rejection and all-or-nothing behavior.

### R4 — P2: make checked reserve refusal atomic

`native/mjolnir_relay/src/owner_book.rs:289–293` debits residue before checking cumulative `reserved`, then updates `reserved` before checking `next_receipt`. A checked failure therefore leaves mutations behind. Independent boundary probes seeded a valid conserved row with `reserved = settled = u64::MAX`: reserving one byte returned `Overflow` but reduced residue by one. Seeding only `next_receipt = u64::MAX` returned `Overflow` after incrementing reserved, with no live receipt, breaking conservation.

Preflight every fallible bound before committing a reservation. Also validate `start.checked_add(len)`: the current public API accepts `(u64::MAX, 2)` as a writer range. These are synthetic exhaustion probes, not claims that normal configured traffic quickly reaches u64 exhaustion; checked refusal was an explicit acceptance requirement.

### R5 — P2: the accepted bounded root-accounting core is absent

`native/mjolnir_relay/src/owner_book.rs:130–144` has no root slots, full-root identity, slot generations, active/inactive root state, or `rooms_collapsed` counter. No method elsewhere in this module supplies them. Carry/design.md Book requires at most 64 full roots per owner, bounded root length, inactive-slot replacement, and counted collapse while continuing to charge owner totals. The requested core review expressly includes bounded root structures.

This finding does not ask for snapshot construction or export now. The accounting state needed to retain and later export root identity is missing from this claimed core stage. Implement and test those bounds without changing owner-wide quota sharing; alternatively obtain an explicit parent scope amendment before treating this narrower core as accepted.

## Verified properties and limits

- All 10 shipped OwnerBook tests passed locally in 0.29s. To avoid a full dependency build, a temporary `rustc --test --edition=2021` harness included the unchanged complete owner_book.rs inside its module and the exact dependency-free `Mode`, `Limits`, `positive`, and `owner_cap` definitions extracted from admission.rs. No mock Limits implementation was used. This is isolated source testing, not a full relay build.
- Five additional temporary probes passed their assertions: partial settlement is currently unrepresentable; cumulative overflow debits a failed reserve; receipt-id overflow breaks conservation; an overflowing range is accepted; parked debt does not permanently shrink normal burst capacity. Four of these assert defects rather than correctness. Nine self-contained shipped tests also passed in that probe harness.
- Fixed allocation is 4096 rows; admission uses all 32 owner bytes, no eviction, configurable initial cap 1–4096. Live slots are fixed arrays; parked debt uses bounded aggregate counts/bytes, not a historical receipt map. Owner/global live and parked limits are checked before normal transfer. Failed parked transfers retain live receipts and refuse new reserves, consistent with the accepted saturation tradeoff.
- The mutex serializes ledger mutations; session closure does not free byte receipts. Normal settle/release rejects repeats, wrong ranges and stale generations. Normal fractional refill, backward-clock rejection and old-rate clamp passed. No asynchronous callbacks or Arc ownership cycles exist in this core. The probes do not establish exhaustive concurrency or overflow correctness.
- Default construction is off; the unchanged Limits implementation fails closed for `owner_book`; `mint_iroh` admission and Elixir mint sources are unchanged by the target. No new default feature was added.
- Actual lock SHA-256 is `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`, byte-identical to carry/consumer.lock. The lock has exactly one path identity for each of the 19 patched package names, one registry iroh 1.5.0, and iroh-live packages at `747b1bd0567d2f6b019a89633c04e6561ccac460`. This is lock inspection, not successful fresh metadata resolution; R1 blocks the latter.
- The only declared WebRTC path remains `../vendor/moq-webrtc`; the vendor tree is unchanged by this commit. Rollback manifest equals the parent manifest; rollback lock hash is `1845e7c1c664f1055b3c05ac5bbbd7705e95b271bc315fd0923cd4f37ac82357`. Runtime patch hash is `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`; NOTICE names that patch and the public base.
- Fresh reconstruction was successful in a disposable directory, without a sibling development checkout or private fork. Full Cargo compilation, the wire matrix, remote builds, and runtime deployment were not run. Prior accepted artifact coverage remains accepted within its original scope; this review identifies regressions/gaps in the newly added product path.

Only this review document and an additive comment on the existing bead are authored. Other working files and stashes are preserved. Acceptance is withheld for this product stage, not reopened for already accepted fixture evidence.
