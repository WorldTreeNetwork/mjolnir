# Narrow independent review of e1fee97a

**Verdict: ACCEPT the scratch negotiated lite-06 WebTransport payload-quota abort increment.** No narrow repair required. Keep `mjolnir-rurh.4` open. This is not full-meter acceptance, a dependency carry decision, product implementation, a pin change, closure, or deployment approval.

Reader: fresh Codex review session, acting directly as the requested review sub-agent; no children. Reviewed `e1fee97a0c707e9cc222b536891d42ce5b9d8b52`, repository/OpenSpec instructions, bd prime, `.4` and recent comments, living edge-relay contract, quota artifacts, and the accepted profile review. Independent questions were the verified-root boundary, reserve-before-buffer ordering, actual-session gate ownership, callback lock order, session isolation, and teardown evidence. Earlier permit/setup/owner/profile proofs retain their accepted scopes.

## Independent lightweight evidence

Reconstructed affected files from local Cargo Git objects at `4a6f522483168ace392718d68b58a402533c897d`. Applied hook with `-p1`, then wt-setup, fanout, refusal, datagram-send, chunk-remainder, canon-scatter, admission-guard, report-barrier, observer-terminal, account-owner, lite06-profile and quota-abort with `-p0`: all thirteen applied cleanly. All twelve preceding overlays are byte-identical to `1beca00a`. The reviewed commit adds only the three quota spike artifacts; accepted product overlays and product pins are unchanged. Working artifact hashes match:

- Patch: `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904` (a SHA-256, not a Git commit).
- Fixture: `05fd0a74206d91a35ae29b18310e09bdaee1711b419bc2bc7770f4637787c431`.
- Note: `c84b599673d4ee91ee6751f6f5565225fd43d697f4d0019b04b295bbf3ff8308`.

No heavy build or remote runtime access. Framework **1 passed in 1.26s**, CARGO_STATUS=0, 2026-11-30T21:41:35Z–21:44:07Z remains builder-reported. This review independently verifies source/application/hashes, not that binary or its execution provenance.

## Refusal and ownership

The fixture uses signed EdDSA grants through `web_grant`, retained verified leases and the existing trusted-root cluster path. The shared capped owner map decodes all 32 canonical bytes; A and B differ at the last byte. Preassigned expected IDs are assertions, not manual network notice labels. Both clients and the loaded WT listener select lite-06; WebSocket and reconnect are disabled.

After both readers subscribe, Book returns None only for A / Egress / 32. In the reconstructed source, `coding::Writer::frame` (line 56) invokes `Delivery::reserve_frame` (stats line 2565). Refusal records no HeldFrame or permit. The lite publisher checks the false result before buffering/handoff of the payload; frame headers may already be buffered and are not payload. `Meter::reserve` still validates issuer/account/range/flow/length, and this delta does not alter notice/refund logic. None creates no reservation to refund. Existing valid outstanding ranges retain their accepted release/settle behavior; this fixture is not new wrong-range or partial-write evidence.

`connection::start` clones the admitted stats before `with_stats`, then arms one gate after SETUP and guard promotion, before returning the supervision future. The gate owns a clone of that actual protocol session. The mapped join of `supervise` and driver owns the strong gate until completion or future drop. Stats and meter tails share only an Arc slot containing Weak<SessionGate>, so there is no strong back-edge cycle. Observer-account construction creates a fresh slot even for another session with the same owner/account. There is no account-indexed abort lookup or recycled generation lookup: a stale meter retains its old slot; after its gate disappears upgrade fails. Public manual rearming of a reused stats object is not a supported lifecycle proven here.

`Meter::refuse` calls the book first, then the gate. The fixture callback releases its book mutex on return. The inspected writer path holds no model lock there; the model producer refusal paths likewise leave their state locks before calling refuse. Gate firing holds the slot mutex while requesting session abort, but `Session::abort` only writes the close request; the driver performs transport closure asynchronously. It does not synchronously reenter book or model callbacks. AtomicBool::swap makes the gate request abort once, and the session abort itself preserves the first abort. Repeated refuse callbacks are not promised to occur once. No gate is attached in the separate Iroh adapter by this delta.

## What the fixture proves and bounds

A reader is already established when its payload reserve fails. Its `closed()` must return an error whose Debug contains Cancel and excludes Unauthorized. Timeout maps to the literal `timeout`, and success to `ok`, neither of which passes. The checked object is the connection, not the group/stream reset; shutdown and handle drops occur only after assertions. Thus an ordinary local stream Cancel or a swallowed timeout is not enough to pass. The Debug substring is weaker than typed variant matching and is not a general error-classification helper; combined with this controlled source path it does not reveal a concrete false-positive blocker. No runtime error transcript was independently observed.

After A closes, B must receive exactly the 32 bytes of 0xA5 and have a 32-byte egress notice. A has no 32-byte settled egress notice and no delivered frame. A publisher and both B sessions must each remain open for a 400ms observation. This is actual positive B traffic, not merely B timeout liveness. The checks then require A setup count to fall by one, A end_pull to advance by one, A session-pull false edge to advance by one, and B setup count to remain unchanged. The callback records A and excludes B. Counts are bounded observations, not teardown-quiescent forever assertions; notice vectors are owner-level rather than independently reader-labelled receipts. Source ownership supplies the reader attribution in this two-session A scenario.

The successor does not change version selection or the default false profile flag. With no observer hook, reserve remains untracked-success and cannot enter quota refusal; adding a gate does not invent a refusal. The profile flag controls negotiation, not whether an explicitly installed rejecting observer can abort. No new disabled-mode runtime matrix is claimed.

This closes only the exercised WT reader payload-refusal row. Iroh abort, datagram lifetime/composition, coalesced pulls, shared-owner first/last races, remaining partial/cancellation/model branches, production bounded state/debt/export and the explicit carry decision remain with the existing open `.4`. Request-local fetch Unauthorized acceptance is unchanged. Review document and bead comment only; unrelated work and stashes preserved.
