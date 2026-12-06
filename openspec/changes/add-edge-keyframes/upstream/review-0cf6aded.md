# Fresh narrow review of 0cf6aded

Reviewed 2026-12-06: `0cf6aded3710067a20665dc9f8efd81a781166db`, against send-back `64e66afab9fd5c674e703daeb5058d4b063229c4`. Scope: upstream 0007/0008 and repaired proof. Other lanes are excluded.

Verdict: **send back 0007 for one concrete isolation defect; accept 0008's finite delivery/counter repair**. No source edits, Framework builds, CI runs, browser work, upstream publication, or issue closure. Full strict `just ci --all` remains required; U1/U2 and mjolnir-rurh.12.1.1 remain open.

## Required correction: the tail seam changes unrelated groups

0007, post-image `js/net/src/internal.ts:2436–2455`, installs a module-global mutable `tailBytes`. Every existing and future group's trim and takeover read it dynamically (`group.ts:402,775`). The asynchronous turnover test holds that global override across every `fast.next()` and eviction assertion (`stream.test.ts:279–295`). Thus an unrelated ordinary track running in the same module instance also trims at 8 KiB. Restoring the number cannot recover frames it already discarded.

The restore closure is neither overlap-safe nor idempotent. A lightweight local Bun probe executed the exact added setter/getter extracted from the patch:

```text
A = testingTailBytes(8192)
B = testingTailBytes(4096)
restore A -> 33554432 while B remains active
restore B -> 8192 after both scopes have ended
```

This is a reproducible stale-state leak, not a claim that the recorded serial runs failed. The sequential production-budget control only checks the happy-path restore order. `finally` is useful for ordinary assertion failures but does not isolate concurrently active streams or make overlapping restore safe.

The upper bound is correct: the probe rejects zero, fractions, NaN, Infinity, and 33554433; the default remains 33554432. No uncontrolled constructor budget was added in this patch. However, lack of package-entrypoint export does not make this a test-only capability: the production implementation exports the mutable setter from its source module, with no test gate. Source-relative imports can call it just as this test does. More importantly, even legitimate test use changes every production-path group sharing that module.

Replace the global override with an isolated test mechanism whose budget belongs only to the intended test objects and remains fixed for their lifetime. Keep ordinary construction fixed at 32 MiB; do not merely expose an unrestricted numeric production-constructor option. Preserve the upper bound and exercise unrelated tracks during the narrowed test, overlapping test lifetimes, and failure/cleanup paths. These are finite patch corrections, not a demand for a full CI rerun before review.

## Coverage retained and its limits

0007's real-boundary test runs in both compression modes: 36 one-MiB pads, full pad equality on every fast read, an early subscriber at record 27 seeing record zero, then slow and late Evicted, finish and undefined. Original finish/truncated-replay assertions remain. No timeout was raised. The several-tail case writes 48 one-KiB pads under 8 KiB; frame accounting includes inflated data plus bookkeeping, so compression does not evade the small budget. It spans several retained windows and checks each entire `{n,pad}`. The ordinary-budget control reads record zero for the same small workload.

This restores traversal coverage. It is not a direct assertion of the number of trim operations: a mutant that stops trimming after the first eviction could still satisfy slow/late Evicted and all live reads. Do not describe these tests as proving every later reclamation. A later-window corruption delivered to the fast consumer is compared in full, but no JSON transport mutation was executed in this review. The required isolation repair should preserve these cases; an explicit later-window reader/retention counterexample would strengthen the turnover oracle.

0008 checks all 64 fixed-size payloads in order, including the eight-byte sequence and every deterministic tail byte. The actual receive loop calls the same full-slice `payload_error` used by the synchronous negative cases. Local rustc execution of the exact extracted helpers/tests passed the positive case and rejected missing-plus-substitution, duplicate substitution, and corruption of the last byte of payload 20. An additional local helper probe rejected a 65th payload. These are validator probes, not network-mutant runs.

The live extra-delivery oracle is the subsequent three-second `receiver.next()` requiring None; Some(Ok(extra)) and Some(Err(_)) both fail. Missing reads fail by early EOF or timeout; equal-size duplicate substitution fails identity independently of statistics. Sender close is explicitly awaited before EOF and before dropping sockets; there is no abort substituted for finish. Pinned srt-tokio 0.4.4 `Sink::poll_close` closes the input sender, the same `socket.close().await?` used in production egress. Its Stream maps output-channel closure to None, so EOF alone is not a protocol-level proof of the cause of closure. The checked sequence is an explicit successful finish followed by bounded EOF, not an assertion that arbitrary aborts are graceful.

Sender unique == 64, total == unique + retransmit, both data-byte equations, decrypt-errors == 0, tracker lower bounds and reverse-control inequality remain. Receiver unique == 64 is correctly absent. Statistics are sampled before close. No deadline increased.

## Evidence and identities

Both patches applied with zero fuzz to fresh local copies of the retained r3 source. The four post-images exactly match the remote builder scratch files by SHA-256:

- group.ts: `7e894b1c578c2e937d7a7eae093c8b72f0c5732d5d5bb81fb383fa6e302d8be4`
- internal.ts: `3ffd8a702f787708190ff9e7b753c829598c77806a02be17e88a31583b57d6ab`
- stream.test.ts: `c4ad0d815b36a3af1eef22f6ebc82c9e2faf3f643f99863301091845ecd14440`
- server.rs: `128c2f1099ccdf67235282f945895df738c6baa486e7dc8cd5e969f50c7ac2ef`

Read retained controls15/16/17 and inner15/16/17 scripts over read-only SSH. Controls15 has six Bun passes, 258 expects, BUN_LOAD_EXIT 0; compressed boundary 3503.55 ms. It does not have an idle/Cargo completion receipt: its script waited on the tee process substitution. Controls16 has six idle passes, 258 expects, BUN_IDLE_EXIT 0; compressed boundary 251.41 ms. Its Cargo E0107/E0308 failures are **compile failures**, not failed tests. Controls17 after the std::result::Result repair records 34 tests passed at threads=16 (3.37 s) and threads=2 (4.79 s), both exit zero. Scripts use Bun 1.4.4, timeout 5000, eight yes workers for load, KIO_DENY_HOST_TIMERS=1, and the separate probe target. These are builder receipts, not fresh reviewer suite reruns or strict nextest/full-CI qualification.

Fresh hash reads confirm preserved r3 log `b9456bc2d0b95eb7792a5b87c6a5c24c1a323165cf16601d4266358dcafd54f4`, original JSON source `b5778ae1e7c659ac0d7e7d9f1ea8e6553f143394b2490f6c2fc071010736d63e`, original SRT source `a5ab84dc53b9b819af8ba374b582b5f4231e52b31900747a7d62a011be968322`, and old binary `6cebc4759b832e46db23cc4ecb023788ac387b930846fd38ab5386ed81c936f8`. Rebuilt tests use moq_srt-8ecf41219791abf5 under the separate probe target. The preserved index was not rewritten or re-derived here.

The controls7 correction is retained: no-record-ceiling passed at 5002.58 ms with timeout 20000; live-tail passed at 18501.60 ms. Neither is a recorded five-second timeout or a pristine-upstream baseline comparison. Load concern and baseline attribution remain unresolved.

Local probe and receipt copies: `/tmp/mj-review-0cf6/`. Local runtime was Bun 1.3.14 for the standalone setter probe, not the builder's Bun 1.4.4 integration suite. No dependencies were installed. Receipt hashes:

- controls15: `4882c631860257174c9cb69d2a531aea8e55f24070ed95ed24922c680e7eae18`
- controls16: `4c6c9130986e25b80e49395d441bc2d124f6f3bc342a13a4e1386f4df33285b1`
- controls17: `7705db83db2b39c9da28efe5be4ede636f73e3237309df43f4a8352eba0107c7`
