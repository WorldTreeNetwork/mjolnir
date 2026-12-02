# Architecture review: mint lifecycle plan at 44a66c41

> **ADVISE:** send-back
> **READER:** Codex / gpt-6-astra, fresh user-designated review sub-agent
> **CONTRACT:** `44a66c415b58350460221ad5b4bf61ae13547dea`, `carry/mint-lifecycle-plan.md`

Narrow plan amendment requested; the architecture is sound. This is a source/document review, not a reproduction of the earlier probes or an implementation review. Read the current Quota, exporter, Slot and application supervision, .4.10/.4.11/.4.14, and reviews `reviewc2542cca` (including its recorded probes) and `review64c94530`. Product code remains at c2542cca. No tests, heavy builds, remote execution, delegates, deployment, enablement, closure, or change activation performed. This session did not author the plan. No synthetic spawn identity or cross-family review is claimed.

## One acceptance-blocking plan gap

### L1 — P2: make the no-kill Quota-request phase structural

Plan lines 78–81 require the build name to remain held until the actual Quota request is answered or that Quota dies. Line 130 justifies keeping the build's 8 MiB killing backstop by asserting it can kill only after the reply, because heap growth is in encoding. A process-wide heap backstop does not itself enforce that phase boundary. The existing implementation installs it at spawn (`quota_export_slot.ex:150–168`), before configuration and the request; the build does allocate before encoding (`quota_export.ex:509–566`). The plan does not explicitly change when the cap is installed or prove a pre-reply heap ceiling. Bounded source input alone is not that phase guarantee.

If the build dies after enqueueing its request but before Quota consumes it, registration disappears while the request remains. Another attempt may then enqueue another request. A reply alias prevents delivery of a late reply to a dead caller; it does not remove the request from Quota's mailbox. This is the same ownership boundary the plan is meant to repair.

This is a missing architectural guarantee, **not** a newly reproduced default-8-MiB failure. I am not claiming the currently bounded production configuration actually reaches that cap before a reply.

Smallest amendment: explicitly leave the killing heap cap disabled through the bounded configuration/request phase and enable it only after receiving Quota's reply, before encoding. The phase must claim the build name before enqueueing, use one resolved Quota PID for both monitoring and sending, and have no timeout, cancellation, link, or helper failure path that releases the name while that request can still be queued. Once the actual Quota PID dies, its mailbox is gone and releasing the name is safe. Once a reply is received, a subsequent encoding/backstop failure is safe too. No extra keeper, queue, supervisor or registry is needed. A documented pre-reply allocation proof is an alternative, but the phase boundary is simpler.

Plan text is enough to resolve this send-back; do not implement or run tests merely to obtain plan acceptance. Keep .4.10 open.

## Accounting: accepted with the stated single-writer contract

Let O be opened, S succeeded, and L the live exporter's open attempts for the **same captured counter block**. At callback boundaries, `0 <= S + L <= O`, so `F = O - S - L` is nonnegative. Opening increments O and L; sent/off increments S and removes L; failure removes L only. Thus F never decreases for a nonce. The new snapshot itself belongs to L before its failure value is captured. Its own eventual failure is visible in a subsequent snapshot.

Only the exporter may read the two cells to form F or mutate them. Computing F must happen in its serialized callback, after local opening bookkeeping, and pass the resulting integer to the build. With that rule, there is no concurrent writer between the two atomics reads: neither workers nor Quota update those cells, and a replacement exporter starts after the old registered process dies. Individual atomic cells would **not** make a pair snapshot safe with concurrent writers; a future helper-based settlement or parallel exporter would require another review.

The fixed production QuotaExport registration plus the single application child (`application.ex:118–144`) is sufficient for this supported lifecycle. A second anonymous exporter against the same Quota would violate the arithmetic, but production does not start one. Keep alternate names/unnamed starts as test seams, with sequential exporters per Quota; do not turn them into supported parallel production configuration. No additional production lock is necessary.

Crash windows have a consistent linearization:

- Opening takes effect at O's increment. Death before it opens nothing; death after it, even before local state is stored, leaves one abandoned failure for the successor.
- Success takes effect at S's increment. Death after it does not create a failure, even if local removal was not stored. Death before it leaves an abandoned failure. This measures exporter acknowledgement, not an exactly-once physical stdout delivery guarantee.
- After timeout/drop/death, a late build/output success never increments S. Workers report only to their original exporter PID and never own settlement. A stale event is ignored by the current attempt state machine. In particular, a late successful final-marker write may have reached stdout while the attempt remains failed; trying to undo that failure would make F decrease.
- Success is allowed only for a locally open attempt and removes it once. The old process cannot resume after a replacement owns its fixed name. Duplicate results therefore cannot increment S twice.

Capture `{nonce, ref}` once per attempt; settle against that saved ref, never against the latest publication. Count L by that block/nonce, including pending/current/building attempts but not a timed-out worker merely still alive. A Quota-only restart publishes a new zero block; old attempts cannot subtract from its L or increment its S. The copy/launch nonce check rejects crossing incarnations. A still-published old block during a Quota outage is not a leak or a valid new identity: a dead-PID request or nonce mismatch fails, then the next publication resets the space. Retain the already-accepted probabilistic nonce contract.

Check O against max-u64 **before** incrementing it; never wrap or independently saturate cells. Single-writer serialization makes that check sufficient, and S cannot overflow if it increments once for an existing open attempt. At exhaustion, refusals are outside the admitted counter space and no new marker can be built under this policy; do not promise to count infinitely many refusals in u64. No clamp-to-zero is needed or desirable to hide invariant violations.

## Worker lifetimes and bounds: accepted once L1 is explicit

Three fixed names owned by unlinked workers remove the supervised Slot lifetime gap. Exporter/Quota/application-child restarts do not kill those holders. Names must be claimed by the worker before the Quota request, any filesystem operation, or the IO-server request; never send operations to an occupied holder's mailbox. A failed claim returns busy without doing the operation. Waiting for ownership by queueing would defeat this design.

The raw IO worker must have no killing heap cap and must retain its name through the actual raw call and descriptor cleanup. Keep the current 64 KiB config, 32-byte generation-record and chunked-read source limits (`quota_export.ex:59–65,321–350`), bounded generation write, and small explicit inputs; do not capture the whole exporter state in its closure. Ordinary synchronous file errors occur after return and can release ownership. An unlinked IO child still owns its call if the build dies during later encoding.

The output worker similarly retains only one bounded line and no whole-snapshot closure, has no killing cap, and retains its name until IO.binwrite answers or the actual IO server dies. The latter destroys that server's queued request; it is not evidence of physical disk/terminal delivery. Resolve the intended device/group leader correctly when spawning. The injected function sink is a test seam; arbitrary callbacks that spawn their own unbounded operations are outside the production contract.

A process crash before issuing a request owns no residual; a crash after the synchronous operation returns can release safely. Do not generalize that to arbitrary external kills while an operation is pending. This plan covers the specified supervisor/exporter restarts, not hostile process kills, VM failure, arbitrary NIF faults, or arbitrary sink behavior. Nor does it bound Logger's traffic or a driver's hidden downstream buffers. Within those boundaries, one outstanding Quota request, one raw operation and one export-origin IO-server request across restarts is a realistic claim. A permanently stuck holder disabling that export class until return/node restart is an explicit, acceptable parent tradeoff; no automatic release is required.

## Publication, deadlines and remaining precision

Use the one stable production persistent_term key, overwriting `{nonce, ref}` rather than allocating a key per incarnation. Retain old refs only in bounded live attempt records; remove them when those attempts leave the queue/state. A history map keyed by every nonce would be an unbounded leak and is unnecessary. With the fixed worker names and bounded attempts, the live old-block references do not grow per restart. Reclamation/GC timing is not an instantaneous allocator-memory bound.

Correct plan line 134: supervisor intensity limits rapid restart bursts, **not** the total number of restarts over a node lifetime. Replacing a compound persistent term entails VM-wide reclamation work; its cost depends on the VM's process population and retained terms. Accept the infrequent restart-time cost as a limitation, not a small constant or a lifetime-bound proof. Nothing here calls for another counter registry.

The absolute shutdown deadline is structurally repaired by eliminating Slot.write and other synchronous handoffs. Compute it once, check remaining time before every drain/final-build/line dispatch, and pass it through all recursive progress paths. Ordinary snapshots also retain their original deadline through queue residence; do not restart it in pump as current code does (`quota_export.ex:934`). Workers should check the passed deadline before beginning a new operation after a delayed spawn or earlier phase, while an operation already submitted remains owned until return. Expiry never kills a holder. The claim is no additional unbounded wait and 2 s plus scheduling/bounded local work, not hard real-time execution under arbitrary VM suspension or global GC.

The stated exporter-mailbox counts describe its internal protocol under normal serialized ticking, not a bound against arbitrarily many external tick callers or a suspended exporter accumulating stale timer/results. Keep timer cancellation, monitor cleanup and tagged late-result handling; fixed names bound outstanding operations, not every arbitrary message sender.

## Handoff

Amend only the pending-request/backstop phase contract (L1), and correct the restart-intensity wording. Preserve the accounting single-writer/captured-ref rules and the deadline dispatch rules above when implementing. No whole-queue redesign is requested. The existing proposed regression tests remain implementation acceptance work, not prerequisites to this architecture review. .4.10, .4.11 and .4.14 stay open; this verdict grants no product acceptance, activation, enablement, deployment or closure.
