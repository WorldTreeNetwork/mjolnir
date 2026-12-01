# Setup-owned observer account (successor to the accepted runtime)

Review `ecd6e4ab` (of `172ad773`) sent back R1 (`mjolnir-rurh.4.1`). Any session account minted by `account_of(root)` at cluster admission exists before the setup hold, so it cannot name the hold's root generation. Resolving it later against current names aliases across time:

- a closed room's handle can charge a different live room;
- an old generation's handle can charge the reopened generation.

The parent rejected hash and current-name identity. This design removes the lookup.

## Decision

The setup hold owns the session's observer account. That is the smallest runtime extension:

- `moq_relay::SetupHold` gains a provided method, `fn account(&self) -> Option<u64> { None }`.
- `connection::start` rebuilds the session's stats from `hold.account()` right after `admit_root` and before SETUP OK, through `observe::setup_session`.
- With a book and a root map installed, a hold without an account refuses the session (`Unauthorized`).
- With no book installed, the admission session is kept unchanged.
- `account_of` stays the verified-owner admission gate. Its value is no longer any session's account.

This changes the carry artifact. Successor tree `205fc771098e7e2a73aac400d9466a9f7c6adf61`, delta SHA-256 `2551387c7fc5d42a786b881426a58dc6d1c88287098e5be4f844a951b5ec4e66`. The accepted `runtime.patch` (SHA-256 `0c1ed479…`, tree `414417c3`) is **not** declared unchanged. It is kept byte-identical as the base, and `carry/runtime-setup-account.patch` is a declared successor delta on top. `moq-carry.sh` applies both, checks both hashes, and pins the successor tree. The delta is 36 added lines in `rs/moq-relay/src/{setup_hold,observe,connection}.rs`. No `moq-net` change, no new feature, no scratch hook.

## Call order and boundary

```
WebTransport (moq-relay)                       product (enforce.rs)
cluster admit:  observe::session(root) ──────▶ account_of(root): verify owner, admit row
                 (gate only; Unmapped → Forbidden)   returns owner-only handle (ctx bits 0)
connection::start:
  hold = admit_root(root) ───────────────────▶ open(root): session cap, book.open_session,
                                                 book.open_root → RootOpen(full root, gen),
                                                 claim ctx slot, epoch += 1 → hold
  stats = setup_session(stats, hold.account()) ◀─ handle = account|slot|epoch
  request.with_stats(stats) … SETUP OK
  supervise(…, hold) … meters reserve(handle) ─▶ charge: ctx[slot].live && epoch match
                                                   → that RootOpen; else owner+retained
  drop(hold) after end report ───────────────▶ close_session, close_root once, ctx.live=false

Iroh (product iroh_sessions.rs): open(root) → hold; stats = observer_account(hold.account());
  hold dropped after run on every path.
```

## Handle and lifetimes

`handle = account (13 bits) << 51 | slot (6 bits) << 45 | epoch (45 bits)`.

**Slots.**
- Each owner has at most `max_sessions` (≤ 64) context slots, created lazily and never more.
- A slot is live only between `open` and the hold's drop.
- Each claim increments that slot's epoch. Epoch 0 never names a context, so `account_of`'s owner-only handle cannot charge a room.

**Bounded abandonment.** A context exists only inside a hold.
- WebTransport: `connection::start` moves the hold into `supervise`, and every early return drops it.
- Iroh: every error path drops the hold, and the success path drops it after `run`.
- `account_of` allocates nothing but the bounded owner row (4096 cap, as designed).

So an abandoned setup never leaves a context, and owner and slot tables stay bounded by the owner cap × the session cap.

**No reuse while stale callbacks are possible.**
- A late reserve after the drop sees `live == false` or a newer epoch, and charges owner + retained.
- An epoch is never reused. A slot whose epoch would pass `2^45 − 1` is retired permanently: never reclaimed, so it cannot alias. One fewer slot then remains for that owner, and a refused open is the fail-closed result.

**Root generation.**
- The context stores the `RootOpen` from the hold's own `open_root` call: the exact full-root slot generation, or `Collapsed` when the breakout was full.
- Receipts capture that generation at reserve, so late settles after a replacement go to retained, as accepted.

**Attribution contract.** Every reserve made while its hold is live charges exactly the root and generation that hold opened. Reserves after the drop charge owner + retained. No hashing, no current-name lookup, no collapse of representable live roots.

## Tests (product)

- Review `a4df047f` interleaving, held setups at the cap, slot churn, reconnect cycles, and same-owner late callbacks: all kept, rewritten to use hold accounts.
- Review `ecd6e4ab` probes, translated (the forced-collision cases become unrepresentable without a hash, so their shape is kept with real holds):
  - a closed room's handle while a sibling (possibly in the same slot) is live → sibling 0;
  - a closed sibling's handle while the other room is live → survivor 0;
  - a stale handle after the same root's slot is replaced and reopened → new generation 0;
  - a stale handle after a same-root reopen with no replacement → new hold 0.
- Epoch exhaustion retires the slot. `account_of` handles never charge a room.
