# Product re-review: mint export at 850afecc

Disposition: **ACCEPT — complete MINT stage, within the limits below.** Fresh user-designated review sub-agent, no delegates. Exact source `850afecc7afafb452a00979689f2f3642a8ab05b`, parent `f44f3df9f946a9a9f4477035e398ef9397cf564c`. Reviewed the combined repair since `1e0e3118` against D1 in `dd688585` ([prior review](review1e0e3118-product-mint-export.md)). No new blocking finding. Only review documents and bead comments changed. No source fix, enablement, deployment, fold or issue closure.

## D1 resolved

- **Build transitions** (`lib/mjolnir/relay/quota_export.ex:617`): `dispatch_allowed/1` checks the original absolute deadline and exporter liveness before the Quota request and after its reply. The post-reply check precedes the killing heap cap and generation; the further check precedes encoding. A late reply cannot initiate generation IO or encoding. The request still targets one resolved Quota PID with infinity timeout; an outstanding request retains its unlinked, uncapped build holder until reply or target death.
- **Raw worker** (:644, :698): the caller checks before spawning, and `io_worker/3` checks before claiming and again before acting. Once admitted, the raw operation and cleanup retain the name until actual return. Timeout only abandons the wait; it does not kill the worker or release ownership early.
- **Output worker** (:1145): `out_worker/4` checks both expiry and exporter death before claiming and before writing. A delayed body with an expired deadline or dead exporter performs no write and claims no name. An admitted IO-server request remains owned until reply or server death; it is never killed to meet the deadline.
- **Shutdown continuation** (:1193): `finish_sync/2` clamps an existing current snapshot to `min(current.until, shutdown_until)` before processing any reply and calling `line_done/3`. Recursive `send_line/1` therefore uses that clamp; queued snapshots likewise receive the bound through `pump/2`. Shutdown waits share one absolute deadline. The multi-line regression passes: only the one already handed-off line may finish after stop, with no continuing snapshot drain.
- **Generation latch** (:628): the nested post-generation error path returns the allocated latch, rather than reverting to the input latch. Independent suspension probe let generation complete, resumed the build after expiry, and observed `{:error, :deadline, {nonce, generation}}` with generation equal to the disk record. After the exporter processed its timeout, the stale result produced no output or success (issued 1, failed 1, sent 0, open 0). Only a matching active pid/tag result is applied; abandoned results cannot settle a stale attempt.

## Evidence

Independent local checks on the exact source:

- `TMPDIR=/tmp/mjr850 mix test test/mjolnir/relay`: **114 passed**, seed **748333**, **18.5 s**. Includes the ordinary-attempt trace positive control, default 2 s final deadline and 100 ms tick late-reply tests, delayed-worker cases, multi-line shutdown, ownership/restart/stalled IO tests, and accounting regressions.
- Red control: loaded the exact pre-fix `1e0e3118` exporter source into a separate Mix VM in memory, leaving the working checkout and BEAM files unchanged, then ran only the two new late-reply tests. **Both failed**, each with `["quota-generation"]` instead of an empty directory, seed 850. This reproduces D1, rather than relying solely on a negative trace assertion. The old source lacks `io_worker/3`; the failure is the real generation-file side effect, not that missing function.
- Independent worker-body probe kept each worker alive after its return, and checked its registered name while it was still alive: expired and orphaned IO/output bodies all returned `{:error, :deadline}`, with no claim and no operation.
- Independent allocated-latch/stale-result probe passed as described above. [Probe methods and script](review850afecc-probes.md).

Builder evidence is separately attributed: **114 relay tests across three runs**, and **2082 full Mix tests passed** with `TMPDIR=/tmp/mjt`, as recorded in the commit and lifecycle plan. This reviewer did **not** rerun the full Mix suite. Existing compiler warnings appeared. No Rust/Framework build, production access or deployment was performed.

## Accepted limits and remaining work

This accepts the complete narrow mint stage by resolving D1 and retaining the prior M1a/M1b accounting, M3 ownership, compact policy copy, capped input, nonce/format 2, and assembler acceptance. The exact request-ownership bound is preserved: at most one fixed-name build request holder, one raw-IO holder and one output holder per production node. Failed claims dispatch nothing to the holder; no replacement queue or keeper was added. A permanently blocked operation deliberately holds its class unavailable until return or node restart.

Deadline checks are cooperative phase-admission checks. The tiny interval between checking time/liveness and executing the next instruction can cross a deadline or exporter death; this is not an atomic check-and-dispatch operation or a hard-real-time preemption guarantee. Likewise an already-admitted raw operation may finish its filesystem steps and cleanup, and the one line already handed to output may finish. Source and tests establish no deliberate continuation into a fresh phase after observed expiry/death, bounded exporter waiting, and retained outstanding ownership—not cancellation of syscalls, instantaneous scheduler service, or a prohibition on completion after shutdown. The tests use a 250 ms scheduling margin, not a universal latency guarantee.

The single registered production Quota/exporter structure remains part of the contract. Arbitrary concurrent anonymous exporters, hostile worker kills, callback-spawned independent work, VM failure, shared Logger traffic, driver-internal buffering and instantaneous allocator reclamation remain outside the accepted boundary. No guaranteed worst-case build fit is claimed.

The historical worst-case build failure at a 10 s deadline before kill logging remains **unexplained on mjolnir-rurh.4.12**. Passing runs do not diagnose it. **mjolnir-6d1y** remains separately open for the prior unrelated PublishedPorts registry-count failure (2076/2077 in that independent full run, isolated pass); the builder's newer full pass does not establish its cause or repair it.

Keep **mjolnir-rurh.4 and .4.9–.4.14 open**, and keep **mjolnir-6d1y open**. Mint-stage acceptance permits advancing to the full product gate audit of mint, relay enforcement/export and integration evidence. It does not grant full-product acceptance, flag enablement, deployment, folding or closure. Relay acceptance is inherited, not newly audited here.
