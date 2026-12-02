# Next proof: WebTransport setup-owned context

Scratch only. This directory is not the reviewed hook patch. Do not edit `moq-4a6f52248-hook.patch` or `hook-spike-4a6f52248.md` while `eb5fcba450b897ce54e8a46b7d508cb9454bd57f` is in review. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` stays. No web-decider guard. No product edit and no pin move.

`harness.rs` is a local state model. It is not an actual WebTransport proof. It does not call `request.ok`, it does not open a session, and its printed lines cannot satisfy the setup fixture. A real proof has to patch a scratch `moq-relay` `connection.rs` `start` after the verified grant and before `request.ok`, carry an owner `Admission` guard through preparing, ok, and `supervise`, and drive an ephemeral WebTransport client through cancel, error, and close, with a second owner as the control. That patch was not started. See the resource block below.

## Debt is proposed and not this runtime

Parent has not accepted permanent debt reducing usable capacity until restart. The hook reviewer is still comparing a rate bucket with an outstanding book. Do not integrate either into the relay.

Two different books:

- Unrefunded spent credit. Bytes the stream already took, and that a later reset can no longer acknowledge, stay on an outstanding book. They are not refunded and they are not settled known-N. The rate bucket still refills on its normal clock. Ordinary cancellation does not erase that outstanding delivery, and it does not permanently shrink the burst.
- Permanently subtracting burst capacity. Treating that same remainder as a reduction of the cap until process restart. After an ordinary cancel the tenant can no longer use the refilled burst. That locks the tenant. It is not accepted. It is not a quieter reading of the accepted goal.

`harness.rs` now follows the accepted split. A 12-byte park leaves that debt on the row and leaves residue at 28 of 40. Refill of 12 restores residue to 40 and does not settle the debt. Dropping the observer does not erase the row and does not grant a fresh burst. This file is still only a model. It is not a WebTransport proof and it is not wired into the relay.

## Resource block for the actual setup proof

Measured 2026-11-28. No build was started.

- Mac data volume: 1.9 GiB free. The existing relay target is 24 GiB and already contains `moq-relay` debug fingerprints. The hard stop for a heavy Mac build is 1 GiB. The last warm `moq-net` incremental compile on this target dropped free space by about 1 GiB. A `connection.rs` edit recompiles `moq-relay` and needs a WebTransport client on top of that. That does not fit in 1.9 GiB. Do not cargo-clean the 24 GiB target. Do not start a second target.
- Concrete need before a Mac compile: at least 8 GiB free on the data volume with that same `CARGO_TARGET_DIR`, one job, incremental, offline. Eight GiB covers the warm `moq-relay` rebuild plus the client without another full dependency compile. It is not a measured upper bound.
- Framework slot was not verified. SSH timed out to `100.121.90.25`, `192.168.0.108`, and `10.43.1.243` (BatchMode, 6–8s). Load, `docker ps`, and the packaging CI process were not observed. Do not treat the slot as free. The existing caches to reuse once the host answers and is quiet are `/tmp/moq-nix-store` and the checkout under `/home/dorje/work/IdentiKey/mjolnir`, not a new target. No production deploy.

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

## Unresolved debt, not accepted

The outstanding book and the rate bucket are separate. Nothing here is wired into `Admission` or the hook spike.

- One outstanding row per account can remember bytes the stream took and then could not acknowledge. Dropping the observer must not delete that history and must not pretend the bytes were never sent. That is unrefunded spent credit.
- The rate bucket refills on its normal clock. Ordinary cancellation releases the session slot and returns only the unwritten remainder. A tenant can send again after refill. Permanently subtracting the burst until restart is not what `harness.rs` does.
- The session slot still releases on close. That release is independent of both books.
- No relay patch, no product path, and no hook-patch edit implements this. The hook reviewer is still comparing the two semantics. Wait for that return before any runtime.

## Required matrix, not run on a relay

`harness.rs` only models session phases. Passing it does not satisfy this matrix. The setup cases below are unimplemented until a scratch `connection.rs` and a real client exist.

1. Valid grant, reserve while still pending, before the modelled SETUP OK. A second session of that owner at cap is refused. The other owner is admitted.
2. Pending cancel before SETUP OK. Pending returns to 0. Sessions stay 0. The owner row remains.
3. Handshake timeout on the same pending guard. Same release.
4. `preparing` failure and `request.ok` failure. Same release. No live session.
5. Run close releases the live slot once. A second release is a no-op. The other owner is untouched.
6. Two-owner isolation at session cap 1, and two readers of one account sharing one payload cap.
7. External observer on a real writer. Outstanding unacknowledged bytes stay recorded. Dropping the observer does not refund them and does not grant a fresh burst. Refill restores rate credit. The harness models that split. It does not observe a real stream.
8. Known N, two actual reader paths of one account, after the hook review, on a real stream. Not two local settle records.
9. Delegated datagram and fetch are named obligations. The model has a slot for each and marks them `not_run` until a real relay drives them. A local `take` is not a delegated wire handoff.

Still gated after that, on an actual relay, and only after this semantic review: pending cancel, handshake timeout, and run close against `connection.rs`; mixed Iroh and WebTransport on one `Admission`; one group delivered to two readers; delegated datagram and fetch with the external observer. Not a full meter.
