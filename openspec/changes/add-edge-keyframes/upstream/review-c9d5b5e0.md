# Independent review of c9d5b5e0

Reviewed 2026-12-06: `c9d5b5e0e1c8860e00276aafafd7fba35fd32464`, patches 0007/0008 and `ci-r3-repair-20261206.md`.

Verdict: **send back for finite test-contract gaps**. The counter correction is justified, but the requested original coverage is not fully preserved. This is not a demand to rerun full CI or resolve U1/U2 as a review prerequisite. No implementation, upstream publication, issue closure, build, container launch, or test-suite rerun was performed. Only this review and a bead comment are written.

## Required corrections

1. **0007 loses traversal of several complete tails.** At `stream.test.ts:249`, 100 one-MiB records become 36 for both compression modes. The 32 MiB budget in `js/net/src/group.ts:35,663` includes per-frame charges and trims while over budget. Existing probes corroborate first eviction at 32 records, not 28. The replacement still reads each live record before the next append, rejects both the stalled and late readers with Evicted, and checks end-of-stream. It therefore exercises repeated shedding near the first boundary and retains the live read/write interleaving; it does not merely avoid eviction. But 36 MiB is only 1.125 tail budgets, whereas 100 MiB traverses more than three. A regression triggered after a full retained window has itself been replaced is no longer exercised. Restore a bounded several-tail scenario for both modes while retaining the actual 32 MiB boundary case and the default five-second timeout. A separate inexpensive test seam for repeated tail turnover plus the real-budget boundary case is one possible approach; simply renaming the test or increasing its timeout does not satisfy this review contract.

2. **0008 needs an application identity assertion independent of counters.** The unchanged `server.rs:865–879` sends 64 identical `[7; SRT_PAYLOAD]` messages and discards every value returned by `receiver.next()`. It asserts 64 successful reads, not 64 correct distinct payloads. A missing message replaced by a duplicate, or a corrupt/truncated payload, can pass the application loop. The revised rx byte equation cannot detect equal-size duplicate substitution. This weakness existed in the original loop, but the requested replacement contract explicitly requires missing/duplicate payloads to remain detectable. Encode a sequence identity in each of the 64 fixed-size payloads and assert the full expected payload at each read; check stream completion after a graceful sender finish within a finite deadline to detect extra delivery. Keep the sender unique/retransmit and byte assertions and the tracker lower bounds. Do not reinstate `rx_unique_data == 64` as a substitute.

3. **Correct the sixteen-worker evidence description.** `r3-repair-controls7.log` reports the no-record-ceiling test as **pass**, 5002.58 ms, with all three tests passing. Its retained `inner7.sh` uses `--timeout 20000`, not 5000. The live-tail test in that run takes 18501.60 ms. Thus 5002.58 ms is an observed duration exceeding the ordinary budget, not a recorded timeout failure. Preserve it as an unresolved baseline/load concern; the eight-worker green result does not close or waive it. If another actual five-second timeout receipt exists, identify it explicitly. The current evidence does not establish that failure or attribute it to an upstream base revision.

## Pinned SRT semantics

Read the retained registry source for **srt-protocol 0.4.4**. The Cargo.lock checksum and cached crate SHA-256 agree: `22790a85cd5d34355e9fc246ded6a1f037add6fd0e0efe4d4914c2d51c20f246`.

- `protocol/sender/mod.rs:206–226` increments tx_unique_data for Send and tx_retransmit_data for either retransmit action. `connection/mod.rs:178–187` increments tx_data and tx_bytes for emitted DATA packets, including retransmissions. Requiring tx_unique_data == 64 and tx_data == tx_unique_data + tx_retransmit_data is appropriate for the settled report used here.
- `protocol/receiver/mod.rs:120–145` increments rx_data/rx_bytes before decrypt/acceptance. Accepted actions increment rx_unique_data unless is_recovered is true. `is_recovered` at 243–248 returns false for ReceivedWithLoss; `buffer.rs:383–403` constructs that action when appending beyond a sequence gap. It is not a direct count of delivered application messages, nor a simple test of the packet retransmitted flag. This supports rejecting rx_unique_data == 64 as the application oracle. The observed 67 alone does not trace which action produced each increment; the claimed specific path remains an explanation consistent with source, not a packet-level trace.
- `packet/mod.rs:40–45` defines 20 IPv4 + 8 UDP + 16 SRT bytes; `packet/data.rs:142–144` adds payload length. `server.rs:190` subtracts 28 per packet. Therefore the revised data byte equations genuinely check `reported bytes - 28 * packets == packets * (1316 + 16)`. They are not literal self-equality: a wrong header subtraction or packet size fails. They are nonetheless counter/size conservation checks, not independent delivery checks.
- Both final Wire lower bounds and the reverse-control inequality remain untouched. The new rx_decrypt_errors == 0 is useful but cannot replace payload verification.

## Evidence and focused checks

Both patches passed zero-fuzz dry-run against local copies of the exact retained r3 files. Fresh remote SHA-256 reads matched both original source hashes in the repair note, the old binary hash `6cebc4759b832e46db23cc4ecb023788ac387b930846fd38ab5386ed81c936f8`, and r3 log hash `b9456bc2d0b95eb7792a5b87c6a5c24c1a323165cf16601d4266358dcafd54f4`. No original source, log, binary, or index was rewritten.

Read the retained controls and scripts, rather than repeating their experiments. Controls3 records old-binary threads=2 green and threads=16 red. Controls11 preserves the old-binary dump: 66 total, 64 unique, 2 retransmits, 89760 bytes = 66 * (1316 + 16 + 28). Controls13 records the intermediate receiver assertion failing at 67 versus 64. Controls14 uses the distinct `/probe-target/debug/deps/moq_srt-8ecf41219791abf5` and records 30/30 green at threads=16 and threads=2, with the old binary hash unchanged afterward. Those are focused libtest results, not the original nextest CI run or full-CI acceptance.

Controls12 and inner12 confirm eight yes workers and Bun 1.4.4 with explicit 5000 ms timeout: three compressed tests pass, live-tail 2696.95 ms; idle 253.89 ms. The checked-in patch changes no timeout. The failed cargo attempts in controls12 are superseded only by the successful focused cargo execution in controls14, not erased from history.

The r3 failures belong to the staged port tree. Old-binary reproduction supports the SRT test-oracle diagnosis; JSON load sensitivity supports a runtime-budget explanation without proving absence of every possible concurrency defect. These observations do not establish a pristine-upstream baseline comparison. Preserve the prior failures and open baseline attribution. mjolnir-rurh.12.1.1, U1 and U2 remain open.

Local evidence copies: `/tmp/mj-review-c9d5/`. SHA-256 of retained control logs:

- controls3: `7f621733361226cd352dd13e2bf1abbdc55d4c0b4d5b1316844c83f95e8f1631`
- controls7: `f7161d00dc4a61166fc6ba92f33c437ea69063af666c7e4e61715e65280f991c`
- controls11: `7e214b97d24ed6d2858b85c416f7d0a19b67a87f8f26ebc316d692547d71b95e`
- controls12: `0f36db8f6031fde1e8acaddb2572cf7959307a11212e01419a01b443507a58cf`
- controls13: `34dc2853f62e71b4d8d240aec29df5582f2ec8d5155a94c9a39f4244da93e554`
- controls14: `cce6e19f690d1fdee8d9b821eb83d04443233d326d8a5ccb3adba6580965648b`
