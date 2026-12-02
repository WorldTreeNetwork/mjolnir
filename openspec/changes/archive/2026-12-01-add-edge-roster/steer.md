# Steer — add-edge-roster

Orchestrator decisions for the second send-back (`2026-11-28-readvise-codex-d3db6e2c.md`). The preparation gate stays open. No route and no page until a fresh accept.

- Path identity stays the accepted gateway identity. A dot inside a segment and valid UTF-8 stay. There is no ASCII-only or 512-byte suffix subset.
- Every dot-leading segment is excluded, including a literal-head grant. Controls and percent-encoded aliases are excluded and are not decoded into another name.
- The full path, root plus suffix, stays within the existing 4096-byte and 32-segment admission bounds.
- Snapshot JSON is at most 512 KiB and 64 members. Either failure refuses before status 200. Sixty-four maximum escaped suffixes do not fit in 512 KiB (`64 * 8194 + 65 = 524481` against `524288`), so the byte cap is not implied by the member cap.
- One delta's JSON is at most 8194 bytes. `8 KiB` is 8192, and one 4096-byte suffix of quotes encodes to `2 * 4096 + 2 = 8194`. The cap is 8194 so a legal suffix is not dropped. The reason is that arithmetic.
- The parser holds 512 KiB plus 1024 bytes of framing (`525312`).
- The live queue is 32 frames and 256 KiB, checked on the exact bytes before enqueue. The snapshot is one separate in-flight frame up to 512 KiB of JSON plus at most 27 bytes of SSE framing, not one of the 32 and not part of the 256 KiB. `32 * 8194 = 262208`, so the byte cap binds before 32 maximum deltas. That is the memory bound. The frame cap still limits small deltas.
- One second is observe-to-enqueue on a stream that can take the frame. It is not a socket-write guarantee.
- Five seconds runs from enqueue through the entire write and flush. A partial write does not restart it. The same five seconds is the maximum queue age. On expiry the edge writes `event: reset` only when that write is immediately writable, then ends. There is no further five seconds.
- The client treats reset, EOF, a read error, and truncated UTF-8 as immediate loss of authority. A bounded reconnect (three attempts, 200/400/800 ms, stop at expiry) applies a new snapshot, including removals. Peer connections this roster generation created follow that set. Invitation-owned peer connections are not closed by roster invalidation.
- Underlying TCP read EOF ends the SSE stream. Completion of the empty GET body does not.
- The vendor origin replay buffer is unbounded and is not capped by these application limits, including while the HTTP sink is stalled.

## 2026-11-28 — lite-06 restart is wire churn

Root fact: moq-net `4a6f522` `rs/moq-net/tests/integration/instance.rs` `next_hop_lost` for `moq-lite-06` expects `RouteKind::Restart` and a new instance, not an in-place update. Repro on this tree: `native/mjolnir_relay/tests/roster_http.rs` `same_path_replacement_is_the_relay_restart` (higher-priority explicit instance of `alice/cam` while the old route is still announced, then the old route is dropped). Observed body: `event: absent` / `data: "alice/cam"` then `event: present` / `data: "alice/cam"`. Bob's session stays up.

Steer: do not debounce and do not hide the pair. Local multi-instance coalescing (`spikes/finding.md` `replacement-while-covered events=[]`) stays a separate historical proof. Roster clients may temporarily remove and re-admit that path and recover on the new `present` in the current generation. This is churn, not seamless continuity. The original "same path replacement is not a leave" acceptance is not claimed for the lite-06 wire. Reversible by restoring that scenario if a later pin delivers an in-place update.

Socket EOF: one `POLLHUP`-only `poll` on a dup of the accepted fd, owned by a `File` dropped when that connection task ends. It does not read, so pipelined bytes stay. It does not treat the empty GET body as socket EOF. A readable-kqueue plus `recv` false-EOF on macOS is why this is not level-triggered.
