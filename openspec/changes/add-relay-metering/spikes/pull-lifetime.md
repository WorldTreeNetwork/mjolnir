# Pull slot lifetime on negotiated lite-06

Successor of review `d3baa693`, which accepts `e1fee97a` as the WebTransport payload-quota abort of one reader session. This row is the residual pull lifetime: one session slot for a subscribe plus an in-flight fetch, datagram lifetime against the same-name stream subscription, and one ticket-ordered shared-owner race. It is not a production change and not a full gate. Pin `4a6f52248` is unchanged. The quota-abort patch `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904` and every earlier permit, hook, and quota patch stay byte-identical.

`begin_pull` receives only the account. Before this successor, every operation called it, so a fetch on a session that already held the slot looked like a second session. `moq-4a6f52248-pull-slot.patch` calls `begin_pull` / `end_pull` only on the session `pull_ops` 0↔1 edge. A second operation on that session increments the counter and does not ask the book again. `session_pull` stays on that same edge. The compare-exchange failure path stores `0` if `begin_pull` returns false. That store is not safe against a second `poll` that has already incremented the same session. This fixture does not race two first operations on one session.

## What the fixture drives

One flag-on WebTransport relay, moq-lite-06 only, `set_lite06_only(true)` before `Relay::load`. Verified owners use the accepted full 32-byte `OwnerTable`. The book caps each owner at one session slot and issues a permit for every payload reserve. It is not a payload-quota book.

Coalesced subscribe and in-flight fetch on one session: one `begin_pull`, one true edge. The other owner, on its own broadcast, is admitted while that slot is held. A second session of the full owner is refused with `Error::Cancel` before `subscribe` returns a subscriber. The fetch does not add a begin. One `poll` of the unfinished group stays `Pending`, so the fetch pull is still held. Dropping the subscribe first does not end owner A's slot. Dropping the fetch first does not either. The last drop in each order is the single `end_pull` for that owner. A later group is not opened on the in-flight fetch.

Datagrams on this pin do not take a relay `Pull`. `admit_pull` runs for the stream `SUBSCRIBE` (`Subscribing::poll_ok`) and for a fetch. After that stream subscribe, `datagrams(name).info()` and `recv` add no begin and no edge. Dropping the stream `Subscriber` releases the session slot while the datagram consumer is still held. A two-second `recv` after that does not deliver. A new session subscribe of the same owner is then admitted. Dropping the datagram consumer adds no edge. `design.md` and `specs/relay-metering/spec.md` still say a datagram subscription counts as a pull. Those files were not edited. This run does not claim queue drop, `FrameTooLarge`, reader rejection, or a second datagram take.

The shared-owner race parks `begin_pull` and `end_pull` on a condvar ticket. The test grants one ticket at a time. Sleeps are not the order. The two first sessions use different broadcast names. While both begins are parked, neither client has a subscriber. Granting the lower ticket admits one session. Granting the other sees `held == 1` and returns false, and that client's exposed flag is still false. The refused task is then aborted. Granting the end ticket before the next begin admits the waiter. Granting a begin while the slot is held adds no edge, and the following end releases it. The owner's edges are `[true, false, true, false]` and its end count is 2.

An earlier run polled the refused `JoinHandle` for 400ms after `begin_pull` had already returned false (`decisions [(1, 1, 0, true), (2, 1, 1, false)]`). That poll let the client keep running, and the exposed flag became true with no further successful `take`. This client retries `Error::Cancel`. That later subscriber is not an admitted slot. The green run does not treat it as success and does not claim it is closed. Same-name fanout of two subscribers, payload-model branches, live datagram transport composition, and Iroh abort stay open. The quota patch does not arm Iroh. Accepted fetch `Unauthorized` and the same-open-group drop tests were not rerun.

## Run

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1 first on `PATH`, `unset RUSTUP_TOOLCHAIN`, `CARGO_BUILD_JOBS=1`, `--offline`, `--test-threads=1`.

`CARGO_BEGIN 2026-11-30T22:53:00Z`, `CARGO_END 2026-11-30T22:53:31Z`, `CARGO_STATUS=0`. Three tests passed, 2.44s. Binary `/tmp/moq-hook-target/debug/deps/pull_lifetime-c28f416055df261c`. Slot released with `CARGO_STATUS=0`. Scratch trees removed. `/tmp/moq-hook-target` kept.

```
cargo test --offline --test pull_lifetime -- --test-threads=1 --nocapture
```

The driver applies the frozen series through `moq-4a6f52248-quota-abort.patch` `-p0`, then `moq-4a6f52248-pull-slot.patch` `-p0`, the unchanged product observe, account-export, and lite-06 Iroh patches, and copies `pull-lifetime.rs` to `tests/pull_lifetime.rs`. Scratch `Cargo.toml` adds `spike-fixture` and `[patch]` onto `/tmp/moq-admit/rs/*`. No `hook-spike`. Committed `native/mjolnir_relay/Cargo.toml` is not edited.

## Artifacts

- `moq-4a6f52248-pull-slot.patch` `f03bbb409d9dcb9f349cd1edf82ac4889adaf4094f2026c891641175dd287aad`
- `pull-lifetime.rs` `b5d9561185778010ab06a771b3fef9924355aee5c7525eeaff268ea8cb5bb4cc`

Not a full gate.
