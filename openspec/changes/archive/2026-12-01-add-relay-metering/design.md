# Relay tenant limits

Contract for `mjolnir-rurh.4`, reconciled after review `0f2cd346` of `5a9653cc`. ADR [`0021`](../../../docs/decisions/0021-relay-metering.md). Feasibility [`spikes/stats-hooks.md`](spikes/stats-hooks.md).

No relay, mint, roster, or moq code in this revision. The hook below is a proposed upstream contract. It is not implemented.

Parent trial numbers are recorded and stay disabled. They are not a capacity promise. The owner-table cap, the mint in-flight cap, and the export interval are reversible design choices for the parent review.

## Identity

`assess` returns a `Grant` only after the pinned verifier accepts the token. The owner is the second segment of `claims.root` when the first segment is the literal `t` and the owner segment is canonical 32-byte base58. Open roots are `t/<owner>/~open/<room>`. Protected roots are `t/<owner>/<room>`. The classifier is literal slash, exact arity, no percent-decode, no trim. A wide root `assess` already allows bills the owner segment and does not get its own counter series.

A mint uses `Mjolnir.Deploy.Owner.mint_owner/1` on the caller `sub`. That result is the owner key. `x-owner-id` and `owner_id` stay ignored.

Open and protected rooms of one owner share session, pull, mint, and payload budgets. The room breakout records the full root. The quota is the owner sum.

## What is counted

| Name | Unit | Where | Resets |
|---|---|---|---|
| Mint | one accepted signature | controller, reserved before the key read, committed on success | token bucket, by time; process restart |
| Sessions | one admitted WebTransport or Iroh connection on the relay | relay, after acceptance, before publish or subscribe | the session end guard, once |
| Pulls | one session that holds a subscribe or an in-flight fetch | relay | when the last subscribe and the last fetch on that session end, or the session drops |
| Ingress payload | media bytes the model accepts for that owner's publishers | relay | process restart; the bucket refills by time |
| Egress payload | media bytes settled as delivered to that owner's subscribers, or datagram bytes a consumer actually takes | relay | same |

Not counted: UDP, QUIC, TLS, and WebTransport framing; `announced_bytes`; `inflated`; SDP; roster SSE; mint bodies; REMB and `b=TIAS`; bytes a reserve refused; bytes `release_egress` returned for reset or loss; transport samples from `Session::stats`.

One pull is one subscriber session, not one track and not one datagram insert. A session subscribed to many tracks counts once. A pooled edge connection is one relay session and, if it subscribes or fetches, one pull, even when several edge consumers share it. That is not end-viewer accounting. A second relay reader session counts again and bills that subscriber owner's egress. The publisher owner's ingress is charged once.

The edge does not add a second session count or a second byte count for the connection it dialed.

The WHIP rail `INGEST_CAP_BPS` (2_500_000) stays a per-publisher safety rail. It is not the tenant meter.

Publisher datagram ingress reserves before model insertion, commits accepted-ingress cumulative only on successful insertion, and refunds a rejected insertion once. Reservation occurs outside the datagram lock with revalidation/rollback under the established lock order. Producer insertion is not subscriber wire handoff and is not a pull. Delegated datagrams are billed at the wire handoff that already meters them: reserve immediately before `send_datagram` / `emit_datagram`, commit only when that handoff says the transport took the datagram, and refund a rejected handoff once. The non-delegated `Consumer::poll_recv` path stays a separate local-take charge and is not an acknowledgement. Each subscriber egress is charged on exactly one of those egress paths, never both. One accepted publisher datagram with two readers therefore produces one ingress charge and two egress charges. A local take is not used for a delegated datagram, because that would bill bytes the wire path can still drop. Streaming datagram variants use the same rule at their handoff. Oversized and full-queue drops at the wire boundary are not accepted payload.

An in-flight fetch is a pull for its lifetime. Its payload uses the same frame reserve and settle path as a subscribe.

## Trial configuration

Off unless `MJOLNIR_RELAY_LIMITS` is exactly `true`. With the flag on, every name in this table is a required positive integer. Missing, zero, or unparsable refuses new work. It does not mean unlimited.

`MJOLNIR_RELAY_LIMITS_PHASE=mint_iroh` is the only partial phase. It applies mint buckets and Iroh session admission together. Pending Iroh handshakes and live Iroh sessions share `MJOLNIR_RELAY_MAX_SESSIONS` for one canonical owner, open and protected roots included. WebTransport admission, pulls, and payload buckets are not enforced in this phase, and the periodic snapshot is still deferred, so `mjolnir-rurh.4` stays open. `LIMITS=true` with the phase omitted, `full`, or any other string fails closed for new mints and new Iroh sessions. It does not turn the unimplemented dimensions on, and it does not leave them unlimited. The product default remains the flag unset.

| Env | Trial value | Meaning |
|---|---|---|
| `MJOLNIR_RELAY_MINT_PER_MIN` | 120 | success tokens per minute per owner; burst equal to that number |
| `MJOLNIR_RELAY_MAX_SESSIONS` | 64 | concurrent admitted relay connections per owner |
| `MJOLNIR_RELAY_MAX_PULLS` | 48 | concurrent pull sessions per owner |
| `MJOLNIR_RELAY_INGRESS_BPS` | 32000000 | ingress payload bits per second |
| `MJOLNIR_RELAY_EGRESS_BPS` | 64000000 | egress payload bits per second |
| `MJOLNIR_RELAY_BURST_MS` | 2000 | bucket depth, both directions |
| `MJOLNIR_RELAY_ROOM_BREAKOUT` | 64 | full roots remembered per owner |
| `MJOLNIR_RELAY_MAX_OWNERS` | 4096 | owner rows in that process; design choice |
| `MJOLNIR_RELAY_MINT_INFLIGHT` | 4 | concurrent sign attempts per owner; design choice |

Directional burst capacity is `floor(bps * burst_ms / 8000)` bytes, checked integer arithmetic, not float. At the trial rates that is 8_000_000 ingress bytes and 16_000_000 egress bytes. A rate or burst whose product overflows `u64`, or whose floor capacity is 0, is malformed and fails closed at startup (relay) or at that mint call (controller).

These sit below a measured large-room ceiling, with headroom for reconnect and the session pool. Revise them from real workloads before production.

## Startup configuration

The relay reads process environment in `settings()` once. It does not watch `relay.env`. Watchers in `main.rs` watch keys and certificates. Relay limits are immutable for the process. There is no mid-process flag transition and no residue reset from a file rewrite.

The mint reads `/etc/mjolnir-relay/relay.env` on each call, as it already does for the TTL ceiling, and validates the same names. That read is not a relay watch. A later call that sees a missing or bad number returns 503 `relay_unavailable` and does not reserve. A later call that sees a lower valid rate refills from the residue already stored. It does not grant a fresh burst. Raising the rate adds credit only through the normal refill, capped at the new capacity. The mint and the relay do not share counters.

A bad limit configuration refuses new mints and new relay sessions. It is not host-wide emergency key revoke. Sessions already admitted under the last good process keep the policy they were admitted with until they end. Because relay limits do not reload, that policy is the process policy.

## Storage

One owner map in the relay and one in the mint, keyed by the owner segment. The relay value is a fixed struct: `sessions`, `pulls`, ingress and egress residue (integer credit plus a fractional numerator), cumulative accepted ingress, cumulative settled egress, cumulative dropped ingress, cumulative dropped egress, `rooms_collapsed`, and the room breakout.

Hard cap `MJOLNIR_RELAY_MAX_OWNERS`. A new owner is refused when the map is full (`tenant_limited` on the relay, 503 `owner_table_full` on the mint). Rows are not evicted. Evicting a row would drop residue and hand the next reconnect a full burst, which this contract forbids. Idle rows occupy a slot until process restart. Cumulative totals stay in the row until restart. An export copies them. An export is not permission to drop the row.

No map per track, per participant, or per `jti`.

Room breakout: at most `MJOLNIR_RELAY_ROOM_BREAKOUT` full-root keys under the owner, each holding ingress and egress totals for that root. When the breakout is full, an inactive room (no live session on that root) may be replaced. The replaced room's bytes are already in the owner cumulatives, so replacement does not add them again. The slot then tracks the new root. If every remembered room is live, the new root does not get a key. Its bytes still add to the owner totals, and `rooms_collapsed` increments by one. `rooms_collapsed` counts replacements and refused breakout inserts. It does not count distinct rejected roots. Distinct rejected roots cannot be counted exactly without remembering them.

Closed rooms under the cap stay until restart so a short test can still read them. They are not a quota. Owner totals never move backward except by process restart.

The mint map holds residue, the fractional refill numerator, committed success count, and in-flight sign count. Same cap, same no-eviction rule, separate process.

No `stats::Registry`. No `moq-stats`. No typed-log event per byte.

## Session reservation

A counter increment inside `spawn_web_decider` is not a reservation. That function grants `Consumer::fixed` and does not retain the session (`lib.rs` 158–197). `moq-relay` `supervise` owns the live WebTransport session (connection.rs 412–448). `session_bytes` there is `Session::stats` transport totals.

The reservation is the admission guard in the next section, not a counter in the decider and not a single `on_end` callback. Pending setup consumes a slot. A handshake that never reaches the reserve does not.

Check-then-increment of the session count happens under the owner mutex inside that guard's constructor. Over `MJOLNIR_RELAY_MAX_SESSIONS`, refuse this connection with `tenant_limited`. Do not mark the token invalid. Other connections stay, including another tenant's and a shared origin. A refused setup is not inserted.

A subscribe or fetch that would pass `MJOLNIR_RELAY_MAX_PULLS` is rejected by `begin_pull` returning false. The publisher session stays. The first accepted subscribe or fetch on that session increments. Further ones on it do not. The last one to end decrements. The session transition mutex serializes first/last operation ownership; the owner quota mutex separately protects the quota inside callbacks. Transient-state contention is refused as specified below. Only that session is affected.

## Payload bucket

Ingress and egress are separate buckets. Refill is overflow-safe:

```text
numer = numer + bps * elapsed_ms
add = numer / 8000
numer = numer % 8000
residue = min(capacity, residue + add)
```

`bps * elapsed_ms` uses a widening or checked multiply. Elapsed time comes from a monotonic clock. A session never refills another session's bucket except through this shared owner residue.

The size unit is a chunk, because ingress commits chunks of a frame. Reserve runs before the chunk can enter the model or the writer handoff. A chunk larger than remaining credit, including a chunk larger than `capacity`, is rejected whole: residue unchanged, dropped counter increased by that chunk, and that session closed with `tenant_limited`. The caller does not wait for a reservation larger than capacity. Other sessions stay up until one of their own reserves fails. New sessions and new pulls are refused while residue is 0.

A frame larger than `capacity` is not promised to be wholly unwritten. Earlier chunks of that frame may already have been accepted. Later chunks reserve on their own. The spike must cover a valid large frame, partial acceptance then exhaustion, and one chunk larger than the burst.

Zero overshoot means no accepted payload without a prior quota reservation. It is not a bound on UDP bytes and not a bound on bytes settled inside one wall-clock interval. The rate envelope is applied when the reserve is taken. A later acknowledgement can settle several earlier reservations in one burst. Acknowledgements do not pace bytes that were already handed to the transport.

Egress reserve happens before `coding/writer.rs` `poll_write` / `poll_flush` hand payload to the transport, or before the first byte of a frame range can enter either path. `Delivery::deliver` is later. `Billing::poll` treats Delivered, Sent, and a transport that reports only that it took the bytes, as observed delivery. That is not a claim of universal peer receipt. Settlement adds the observed byte count to the delivered cumulative exactly once and does not debit residue again. The reserve already took the credit.

For each reservation, `reserved = settled + terminally_released + outstanding`. Release returns only the unsettled remainder and clamps residue at capacity after a concurrent refill. It does not subtract from the settled cumulative. Outstanding reservations survive repeated Pending polls, partial writes, `with_version`, transfer into `Closing`, cancellation, and session closure. Each reservation belongs to one writer range, so multiplexed streams cannot settle or refund each other. A late observation keeps the accounting `Arc` after the session slot is released.

`Closing::drop` only samples settlement. Dropping it does not reset a finished stream, and that stream can still deliver. `Writer::drop` samples and then resets. Neither drop is evidence that unobserved bytes were never delivered. A FIN or a drop does not refund by itself. The spike must show a terminal observation for late delivery, or the counter is defined as delivery observed at this transport boundary and any still-outstanding reservation is held until that observation or a confirmed reset of that same range. The implementation must not refund a range and later settle the same bytes.

Ingress reserve happens before `write_deferred` calls `write_chunk`. The accepted-ingress cumulative is incremented only after `write_chunk` succeeds. A failed write refunds that reservation once. A reserve that returned true is not itself accepted model bytes.

`is_tracked` must not drop a registry-free observer. Billing is enabled by an explicit registry-free predicate. The observer is attached through the existing origin and session path and does not construct a broadcast `Registry`.

The callback receives a length, a direction or kind, and an already bound account. It receives no payload buffer, credential, track name, or query string. It does not log, write, await, or mutate the model or the session while a model lock is held. `datagram::push` runs under the datagram state lock, so the quota primitive is not called inside that lock. The lock order is: owner quota mutex, then model locks, never the reverse. The primitive is synchronous and non-reentrant. Session close is scheduled after those locks are released, through a weak handle. The observer must not hold a strong `Session` that holds the observer. Export copies the bounded rows, drops the mutex, and only then serializes.

The cost of this hook is an unmeasured hypothesis. It is not established as one `Arc` and one virtual call at seven sites.

A known transfer of `N` payload bytes that completes with every reservation settled and none released yields owner ingress `N` and, for each relay reader session, egress `N`. `N` plus one is not an allowance. The account is not the UDP size. Until the scratch spike proves the reservation boundary, this remains the contract, not a measured result.

## Admission

WebTransport does not become a tenant session inside `spawn_web_decider`, and one `on_end` callback on `supervise` is not sufficient. The hook is a fallible admission context at the verified-grant boundary: a registry-free observer plus an owned session reservation. Setup carries that context into supervision. The reservation is taken before SETUP OK. Pending setup counts against `MJOLNIR_RELAY_MAX_SESSIONS`. Setup timeout, cancellation, error, drain, and ordinary close release it once, from a `Drop` guard owned by the setup future, not from a callback placed on some branches. `supervise` still waits for the transport close and the end report. The session slot is released at that chosen point. It is not held until every observer `Arc` dies, because a late byte settlement may still hold an `Arc`.

Iroh uses the same guard kind. It reserves after `decide_within` succeeds and holds the guard across `.ok()` and `run`. A policy rejection before that reserve takes no slot.

Parent decision on assessment `85245099`, option 1. The existing lite-06 wire stays. No new field is added to a published lite-06 message, and the moq pin does not move for this clarification. "Exposed" means an admitted relay serving operation and the payload that operation hands off. A pending client-local `Subscriber` and immutable `TRACK_INFO` are not a positive admission acknowledgement and may exist before the refusal is observed. Metadata access stays under the existing auth rules. This clarification does not permit disclosure of unauthorized track metadata.

A pull is one relay session holding any admitted active wire SUBSCRIBE or in-flight FETCH, including an independent datagram subscription. A lite-06 SUBSCRIBE that carries same-name groups and datagrams counts once. A passive cached or local consumer with no active wire demand does not extend that pull. Admission precedes creation of the serving operation and every payload handoff for that operation. Refusal of one request is terminal `Unauthorized` (`Retry::Never`, stream `0x3b`) before that request delivers any new payload. It does not close the connection, does not poison an unrelated info query or another owner, and does not use a session-wide refusal generation. The sent-back generation patch stays in the spike history and is not the active design. The same session can succeed on a later explicit retry after capacity returns. Cached bytes from earlier admitted work stay distinct from new bytes of a refused request. `Scope::subscribe` is infallible today and `Scope::fetch` has no end event. The proposed guard replaces that shape.

The same-session pull gate is `Idle → Admitting → Held(n) → Releasing → Idle`, with checked arithmetic and a dedicated session mutex. Contention during `Admitting` or `Releasing` is an immediate terminal request-local refusal: no waiter, retry loop, queue, sleep, or spin is created. An explicit later attempt may retry. `Admitting` remains visible until `begin_pull` returns true AND `session_pull(true)` completes; only then may `Held(1)` and its first guard be exposed. A false begin returns to `Idle` without calling `end_pull` or either edge callback. Existing `Held(n)` admits another guard only through a checked increment.

The transition owner holds a provisional reservation after successful begin and until guard handoff. If abandoned before handoff, it completes the true edge if not yet emitted, calls `end_pull` once, then completes `session_pull(false)` once before publishing `Idle`. Successful begin is therefore compensated once; false begin is never compensated. Last-guard release first publishes `Releasing`; `end_pull` and the false edge both complete before `Idle` becomes reusable. All three callbacks are synchronous, bounded, non-reentrant, and non-unwinding, and run with neither the session mutex nor any model lock held. A callback may acquire the owner quota mutex internally and must release it before the transition owner reacquires the session mutex. A callback-contract violation poisons the session gate, refuses further operations, and closes that session; it never publishes reusable `Idle` or retries a callback whose completion is uncertain. Any unconfirmed reservation remains charged until process restart, rather than risking a double refund. There are no parked waiters to strand. Test successful and refused simultaneous first operations, last-drop/new-begin contention, provisional cancellation, checked exhaustion, and callback-contract failure. These tests concern the same session, not merely two sessions sharing an owner.

An independently active datagram wire demand takes the same pull guard before receive or send, including Pending and NotFound fallback onto `SubscribeServe::Datagrams`, and holds it until that wire demand ends. Transfer across fallback does not leak or double-release. A path the metered profile refuses is refused before serving.

Required evidence after advise accepts this text, and not claimed by the amendment: `TRACK_INFO` before refusal, refusal before info, and cached info before the attempt; terminal request `Unauthorized` after full resumption; zero new payload from the refused request and no extra successful take; an unrelated pending info query, already admitted work, and another owner stay up; the same track on the same open session retries explicitly and then carries real new payload with one admission and one last release; refused-request state is bounded under repeated refusal; a datagram-only wire demand at and under the cap delivers new datagrams after stream teardown and is counted, while a passive local handle is not. Pull admission stays separate from each payload-byte reservation. Accepted fetch `Unauthorized` and the WebTransport payload-quota abort stay inside their original scopes.

## Mint order

Today's `issue/1` order stands through owner resolution: principal, room segment, participant segment, ttl, kind, read env, configured, clamp ttl, owner. Limits-config failure is next, before any quota or key work: flag on and a required number missing, zero, or unparsable yields 503 `relay_unavailable`, no reserve, no key.

Two budgets are separate. The success budget is `MJOLNIR_RELAY_MINT_PER_MIN` (trial 120) per minute, burst equal to that number. The failure-attempt budget is `MJOLNIR_RELAY_MINT_FAIL_PER_MIN` (trial 60) per minute, burst `MJOLNIR_RELAY_MINT_FAIL_BURST` (trial 10). Both are checked before `key_mode` and `load_key`. A refusal from either budget is 429 `mint_limited` or 429 `mint_attempt_limited` and does not reserve the other budget.

In-flight sign work is also gated before the key read, atomically with the success token so a busy refusal does not reserve and then refund. Per owner the cap is `MJOLNIR_RELAY_MINT_INFLIGHT` (trial 4). Process-wide it is `MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL` (trial 32). Over either cap the response is 503 `mint_busy` and neither token nor attempt is consumed.

Both bucket reservations and both in-flight slots are acquired atomically before key work. Success spends the success reservation and refunds the attempt reservation once. Failure/cancellation spends the attempt reservation and refunds the success reservation once. Both outcomes release in-flight slots once. Refunds first accrue refill and apply configuration transitions, then clamp to the CURRENT capacity of the refunded bucket. A second completion/refund is a no-op. The same mutex refills, reserves and resolves the uniquely owned reservation.

A monitored owner guard, not only the `issue/1` stack frame, holds the in-flight count. Caller death and process exit release it once. Putting the bucket in `mint.ex` does not remove that monitor.

Open and protected mints share the owner. Existing 400, 403, and 503 answers before owner resolution still win and do not reserve.

When a later mint call sees a new valid rate, residue is refilled at the old rate up to the transition instant, then clamped to the new capacity if the capacity fell, and outstanding reservations in BOTH buckets are kept. Later refill uses the new rate. Fractional credit is the leftover numerator from `bps`-style integer division of the mint interval; it is not discarded and it is not rounded up into a whole token. Flag off stops new enforcement and does not delete rows or residue. Flag on again uses those rows. It does not allocate a fresh burst over a retained account. The same fractional-credit and transition rules apply independently to both buckets. During flag-off or malformed-config intervals, retained accounts continue accruing at the last valid rates; off bypasses new enforcement, malformed config refuses new work. Existing reservations complete using that last valid policy until a new valid transition, then the current policy. Re-enable refills retained state without a fresh burst. A completion resolves its two reservations against current capacities once. Shrinking `MJOLNIR_RELAY_MAX_OWNERS` or the in-flight caps does not evict. New owners and new attempts fail closed while the process is over the new cap. Attempts already in flight may finish.

## Owner saturation

`MJOLNIR_RELAY_MAX_OWNERS` trial 4096 is a reversible policy, not a measured capacity. A new owner is refused when the map is full. Existing owners keep their residue and cumulatives. Rows are not evicted. The map can stay full until process restart even if every row is idle. A 60 second export does not free a slot. Operator recovery is a planned restart: a new generation, every quota reset, and relay sessions interrupted. That is not idle eviction. A later epoch, if one is ever added, keeps active guards on the epoch that admitted them and must not hand a reconnect a silent fresh burst.

## Export

Best-effort snapshots, not a ledger and not a durable promise. Every 60 seconds the process copies bounded rows, drops the quota mutex, and then serializes. A final snapshot is attempted on orderly shutdown. A hard kill can lose it.

Export construction has a hard 16 MiB accounting budget for copied owned field/string data plus encoded JSON, including row/container overhead counted by the implementation. It never copies all room strings first. Reserve a fixed-size owner summary section (maximum 4096 owners and bounded-width fields, at most 4 MiB) before optional room detail. Include every owner summary; omit room details before crossing the remaining budget and report omitted row/byte estimates. Details refer to occupied retained slots, including inactive rooms. Root strings are at most 4096 bytes and include slot generations. Room history is intentionally incomplete.

The serialized whole snapshot is also capped at 16 MiB, split into batches of at most 4 MiB including headers. At most two completed snapshots can wait for output; at most one is constructing and one is transmitting. Therefore total export work is bounded to four 16 MiB budgets plus fixed serializer/log overhead, which must also be bounded. Do not queue uncapped log-backend copies. Stream batches one at a time with bounded output time; output failure drops the remaining snapshot instead of retaining unlimited retries.

Each snapshot has process_generation and a monotonically increasing snapshot_id, with batch_index and total_batches in every batch and a final completion marker. Consumers combine only one matching complete snapshot; a dropped/partial sequence is not authoritative and must never be merged with another. Backpressure drops the oldest pending snapshot. Serialization, output, queue-drop failures each increment export_failures once per failed snapshot. Counters remain in memory unchanged. Log acceptance is not durable delivery; orderly final export is best effort. No credentials or payload appear.

The fixture reads a completed snapshot when one was produced. Restart zeroes accounts, empties the maps, and changes the generation.

## Cleanup

- The session guard releases its session count once, and its pull count if this session held one.
- Room replacement is the only way a full breakout forgets a root, and only for an inactive root.
- Restart zeroes everything.
- Emergency key revoke still drops every session on the host. This node does not change that. End guards run as those sessions die.

## Phases

Architecture acceptance of this amended contract is not permission to edit relay product. The unavailable public API at pin `4a6f52248` stays proved. The positive hook is unproved.

1. This amendment.
2. After accept, mint accounting and local Iroh session admission may be implemented behind the disabled flag. They do not prove bandwidth, pulls, or bytes. WebTransport session admission still needs the embedder admission context.
3. An isolated scratch patch of the dependency may be used to probe the hook. It is not a production pin move, not a `native/vendor` edit, and not an upstream publication. Whether that patch is carried long term is a later decision. The orchestrator allows the scratch probe. It does not allow product integration before the amended contract is accepted.
4. Only a spike that proves the boundary may pin a dependency and implement relay payload buckets.

## Out of scope

Relay product, roster, page, a production moq pin move, `native/vendor`, upstream publication, per-participant kick, a durable bill, Prometheus, changing `INGEST_CAP_BPS`, and TURN class `c2`.

Configuration bound: `MJOLNIR_RELAY_MAX_OWNERS` must be an integer in `[1, 4096]` in BOTH relay startup configuration and the mint per-call configuration. Values above 4096 are invalid, not an export-size override; fail closed using the established invalid-config behavior and retain last-valid state for outstanding reservations. This hard ceiling supports the fixed all-owner summary/export budget. Raising it requires a reviewed export-budget change.
