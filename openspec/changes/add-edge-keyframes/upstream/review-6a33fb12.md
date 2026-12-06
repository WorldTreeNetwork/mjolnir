# Fresh narrow review of 6a33fb12

Reviewed 2026-12-06: `6a33fb12a84d3d54bd1d5b590e99b900ea64aef2` against send-back `847e342f` (report `review-0cf6aded.md`). Scope is 0007's instance-budget repair and its proof. Read root/OpenSpec instructions, bd prime, mjolnir-rurh.12.1.1 history, current patch/proof and preceding review. No product source edits, delegated agents, Framework builds/tests, full CI, closure or upstream publication.

```json
{"verdict":"accept","scope":"0007 JSON instance-budget repair","reviewed_commit":"6a33fb12a84d3d54bd1d5b590e99b900ea64aef2","findings":[],"0008":"accepted, frozen, unchanged","full_ci":"owed","U1":"open","U2":"open","mjolnir-rurh.12.1.1":"open"}
```

## Ownership and limits

The previous ambient mutable default and restore closure are gone. `internal.ts:907` exports a constant 33554432; `GroupState.tailBytes` starts there (`group.ts:120`). Track private `#tailBytes` starts at the same constant (`track.ts:1580`), and `#newGroup` stamps each newly created group (`track.ts:2917`). There is no added global object registry or lifetime cleanup obligation. Existing tracking collections are unchanged.

`bindTrackTail` validates an integer in inclusive [1024, 33554432]. The direct hook repeats validation, as does `stampGroupTail`; source-relative access is real, despite absence from package exports, but none of these entry points can raise the production ceiling. No numeric tail option was added to public `accept`. This is an internal capability, not a claim of an enforceable test-only module boundary.

The track guard checks both cache membership and monotonic `#received`. Group publication calls `#advance`, which raises `#received` to at least key+1; group keys are checked nonnegative. No reset/decrement assignment exists. Emptying cache, aborting a group, finishing or closing the track therefore cannot reopen binding after a group existed. An empty track can be rebound before its first group, as intended. The group stamp rejects already written, closed or mirrored groups.

Trim compares against its own producer state's `tailBytes` (`group.ts:786`). Takeover obtains `state = next.#state` and judges retained unread bytes against that successor's budget (`group.ts:399–413`), not the failed group or some other active fixture. Mirrors are trimmed through their producer; their default state field does not replace the producer's trim decision.

## Coverage and fresh local checks

Applied current 0007 with zero fuzz to fresh copies of retained r3 source, fetched read-only from Framework. All four post-images match builder scratch SHA-256:

- group.ts: `85029c26b410856f6598d6f131d3cd38d0b87e033367b8122b67fc88545d6eea`
- internal.ts: `8eb3bc64f325a313964ab692cc0363763e37dcca30ce90f77374f3e2e4aeb2ef`
- track.ts: `129ebef8537a3d591fa15f835df7e1e80bd7156840f4e775ba81caeefe7073ae`
- stream.test.ts: `eb2b2f9d86f3050e60562f6bae0bd394caec5ff97e9edf6163c8a8eb06dac987`

Fresh local Bun 1.3.14, with copied JS workspace dependencies (no install/build), ran the builder's ten-test filter at `--timeout 5000`: **10 pass, 0 fail, 677 expectations**, 610 ms. Real-boundary compressed/uncompressed cases passed in 305.42/82.56 ms. This is independent local confirmation, not the pinned Linux/Bun 1.4.4 CI environment.

The production case retains 36 one-MiB payloads in each compression mode, full pad equality, record-zero replay at 28 records, slow and late Evicted after crossing 32 MiB, finish and terminal undefined. Small-window cases retain 48 full one-KiB records, entire object equality, replay eviction and finish. Older ordinary groups, ordinary groups born during overlap and groups born afterward keep record zero. Both 4/8 KiB creation orders and corresponding close orders are covered. The takeover test distinguishes a default successor from a 1024-byte successor while a separate narrow group exists. No deadline increased.

The committed overlap tests alone do not distinguish accidentally giving both narrowed tracks the same small budget: both would eventually evict. A fresh local adversarial probe supplies that discriminator. Four 800-byte frames plus bookkeeping exceed 4096 but fit 8192; under both binding orders and both group closure orders, the 4 KiB reader is Evicted and the 8 KiB reader receives the full payload. Repeat on a second group of each track verifies copying beyond the first group. Further probes reject rebinding after group abort/finish and track finish/close; reject NaN, infinities, zero, 1023, 8192.5 and 33554433 through all three helper entry points; and verify retained bytes stay within each budget after five batches of 48 frames, covering continued reclamation rather than only initial eviction. **4 pass, 0 fail, 50 expectations**, 54 ms, same five-second deadline.

Reviewer probe history: its first run used timestamp zero for a second group at key one and correctly raised TimestampMismatch (3 pass, 1 fail). Correcting the probe timestamp to the group's start produced the above green result. This was a reviewer fixture error, not a product regression. Local probe/source/receipt copies remain at `/tmp/mj-review-6a33/`, including `adversarial.test.ts`.

## Builder evidence and remaining gates

Read retained `/tmp/moq-repair-scratch/inner18.sh` and `/tmp/moq-nix-store/r3-repair-controls18.log` over read-only SSH. The script selects pinned Bun 1.4.4, `--timeout 5000`, the ten-test filter, then eight `yes` workers with cleanup. Green receipt: 10 pass/0 fail/677 expectations for both idle (482 ms) and load (4.40 s), both exit zero; compressed boundary 302.37/2899.06 ms. Receipt SHA-256: `6ff9ab869c15edcbd1529ff28a57a52d36bc31a99f4d2c8d793770c1f5bfb789`. Cgroup limits remain the builder's documented context; this review did not relaunch or independently reconstruct that container.

The retained log contains the green run and an appended summary of the red run, not the red run's complete raw output. Its summary and proof agree: `8 * 1024.5` equals integer 8196, so expecting rejection was a fixture error. Corrected `8 * 1024 + 0.5` is fractional. This is not evidence of a product validation bug or a product red/green fix. Historical controls7 remains a pass under a 20-second timeout, not a recorded five-second timeout or a pristine-upstream comparison.

0008 is byte-for-byte unchanged from the accepted review; no concrete regression was found and its acceptance is not reopened. Full strict `just ci --all`, U1/U2 and mjolnir-rurh.12.1.1 remain outstanding. This finite acceptance is not full-suite qualification, issue closure or publication authority.
