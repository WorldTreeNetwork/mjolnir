# Next proof: WebTransport setup-owned context

Scratch only. This directory is not the reviewed hook patch. Do not edit `moq-4a6f52248-hook.patch` or `hook-spike-4a6f52248.md` while `eb5fcba450b897ce54e8a46b7d508cb9454bd57f` is in review. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` stays. No web-decider guard. No `moq-relay` patch, no product edit, no pin move, until a parent accepts these semantics.

`harness.rs` is the executable model of those semantics. It is one file and does not link moq. It is not a relay and it is not a meter.

## Where the guard attaches

`spawn_web_decider` (`native/mjolnir_relay/src/lib.rs` 160–198) checks a grant and returns `Consumer::fixed(grant)`. It does not own `request.ok` or the session. A counter or a `Guard` there dies with that call, before SETUP OK and before `supervise`. That shortcut is rejected.

The live boundary is upstream `rs/moq-relay/src/connection.rs` `start` (105–195) at pin `4a6f52248`:

| Exit | Lines | Slot |
|---|---|---|
| Own-identity refuse, admission timeout, admission `Err` | 104–134 | none, the grant is not verified |
| Verified `Admitted` | 129–143 | reserve here, owner from the grant, phase pending |
| `lease.preparing` error | 160–165 | Drop releases the pending slot |
| `with_quic_limits` error | 169 | Drop releases |
| SETUP reply still pending at the drain deadline | 177–179 | handshake timeout, Drop releases |
| `request.ok` error | 180 | Drop releases |
| `request.ok` success | 180–189 | `ok` then `run`, move the guard into `supervise` |
| `supervise` session close, lease end, or drain | 412–462 | release the live slot once |

`supervise` waits for transport close and the end report. The session slot is released at that return, not when every observer `Arc` dies. A late byte row may still exist. `session_bytes` (467–472) is transport totals, not this meter.

## Shared policy with Iroh

Iroh (`iroh_sessions.rs` 105–193) already uses `Admission::decide` after `decide_within` succeeds, then `setup`, then `handshake.ok` under the handshake timeout, then `ok` and `run`. Policy rejection before `decide` takes no slot. `cancel` on setup error, ok error, and timeout. `drain`, `cancel`, and `expire` in `run` (196–218). `Guard` `Drop` (`admission.rs` 248–251) releases once because `release` sets `Phase::Released`.

The same `Guard` is the shared policy. WebTransport does not get a second counter. The difference is only the carrier:

- Iroh holds the guard in `admit` / `run`, because that task owns handshake and the driver.
- WebTransport holds it in `connection.rs` `start` / `supervise`, because the decider does not.

Reusing the phase machine is safe. Borrowing the Iroh function as the WebTransport proof is not: the decider returns before `request.ok`.

Owner identity matches Iroh `billable_root` (243–256): first subscribe or publish pattern whose trimmed path `owner_of_root` accepts. Open `t/<owner>/~open/...` and protected `t/<owner>/...` share one row. Two owners do not share a session count.

## Unresolved debt, proposed

This is the operational bound for the hook's parked writer prefix. It is not accepted product behavior.

- One row per account. The row records held, released, settled, and unresolved debt. It is not deleted when the session count returns to zero.
- Bytes the stream never took are released and stop counting.
- Bytes the stream took, when the writer is dropped and the stream is reset, become unresolved debt on that account row. They are not settled known-N. They are not refunded.
- Dropping the observer does not delete the row and does not restore capacity. The book is process-owned. The observer is a handle. This is the same class of bug as a request-owned quota process: forgetting the caller must not refill the tenant.
- Unresolved debt keeps counting against that account's payload capacity until process restart. Restart is the only zero. There is no eviction and no idle expiry for the debt row.
- The session slot still releases on close. Debt and the session count are different. A closed session can leave debt. A live session can have zero debt.
- Capacity is conservative: `used = held + unresolved debt`. Settled bytes in this proposal do not stay reserved after settlement. Unresolved debt does. A new reserve that would pass `used + len > cap` is refused while the debt remains.

Parent has to accept or replace this before any relay patch. The hook spike's in-memory ledger still drops its debt with the fixture. That spike is evidence of the park. It is not this bound.

## Required matrix, not run on a relay

`harness.rs` runs the local model. It does not open a WebTransport session, an Iroh endpoint, or a moq relay.

1. Valid grant, reserve while still pending, before the modelled SETUP OK. A second session of that owner at cap is refused. The other owner is admitted.
2. Pending cancel before SETUP OK. Pending returns to 0. Sessions stay 0. The owner row remains.
3. Handshake timeout on the same pending guard. Same release.
4. `preparing` failure and `request.ok` failure. Same release. No live session.
5. Run close releases the live slot once. A second release is a no-op. The other owner is untouched.
6. Two-owner isolation at session cap 1, and two readers of one account sharing one payload cap.
7. External handle: the book is not inside the observer. Dropping the handle leaves debt and used capacity unchanged.
8. Known N, two readers, one account: the model settles `N` twice only as two delivery records against one row. This does not claim one relay group was fanned out.
9. Delegated datagram and fetch are named obligations. The model has a slot for each and marks them `not_run` until a real relay drives them. A local `take` is not a delegated wire handoff.

Still gated after that, on an actual relay, and only after this semantic review: pending cancel, handshake timeout, and run close against `connection.rs`; mixed Iroh and WebTransport on one `Admission`; one group delivered to two readers; delegated datagram and fetch with the external observer. Not a full meter.
