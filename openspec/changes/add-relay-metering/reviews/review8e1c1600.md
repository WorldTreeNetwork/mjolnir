# Fresh narrow review of 8e1c1600: Iroh payload weak abort

**ACCEPT the Iroh reader payload-quota weak-abort row at the negotiated loopback lite-06 seam.** No blocking finding or source repair requested. Keep `mjolnir-rurh.4` open. This is not full meter feasibility, production carry, pin movement, closure or deployment approval.

Exact target: `8e1c1600a544bde0f5695ff7bb13a97f80374351`. Fresh review sub-agent, no children. Read repository/OpenSpec instructions, bd prime, `.4`, the preceding narrow review, fixture and evidence index. Only review documentation, index disposition and a bead comment change.

## Session ownership and refusal ordering

In the reconstructed product postimage, `iroh_sessions.rs:105–116` obtains the admitted session and stats, creates the strong SessionGate before polling run, retains it across that await, and explicitly drops it afterward. Cancellation also drops the local strong handle. The stats clone at 193 is taken before the stats passed to publish, serving and handshake are consumed; its AbortSlot is shared, not a snapshot of an unarmed Weak. The gate holds exactly the session returned by that handshake. Each account_session invocation creates a fresh session context even when the verified owner's account id is shared. Thus A's publisher and reader share accounting identity without sharing an abort target.

`stats.rs:3109–3120` calls reserve; `Delivery::reserve_frame:3291–3301` calls refuse and returns false on None, before recording a HeldFrame. Writer::frame forwards that result. Lite buffer_frame_info (`lite/publisher.rs:4519–4521`) returns Cancel before its caller hands off payload. Metadata buffering is not a claim of zero protocol wire traffic. The fixture's conditional refusal is exactly owner A, Flow::Egress, length 32 after arm; no permit is issued on that branch and no refund is required.

Meter::refuse (`stats.rs:3163–3175`) invokes the observer after model locks have been released; Book::refuse's mutex guard ends when that callback returns. Only then does AbortSlot fire the session gate. The atomic swap (`2620–2624`) makes the session abort once-only. Observer refuse itself is per refusal, not globally once-only. The fixture asserts membership in its refused log, not an exact callback count; once-only session abort follows from the source. AbortSlot::fire retains its own slot mutex while calling gate.fire, and Session::abort takes the session close-state lock. These are internal locks, not an observer callback under a model/account lock or a claim that abort is lock-free. Session::abort records the close for the driver; it does not synchronously invoke quota callbacks.

The existing run/Guard path drains on driver termination and Drop releases idempotently through Phase::Released. Pull last-drop owns end_pull and the session's final false edge. No manual fixture decrement substitutes for this cleanup.

## Fixture and scope of the positive controls

The fixture signs owner roots, verifies them through TokenPolicy and derives accounting from the authorized grant. Owners differ at byte 31 and map to distinct ids. The Iroh handler uses the same Admission Arc; four real connections perform setup over loopback with RelayMode::Disabled. Both client and patched handler constrain lite-06, including its ALPN. This is real loopback negotiation, not a public-network or relay-path test.

After both subscriptions exist, the fixture arms the book and writes 32 bytes 0xA5 for A. The reader's closed result must contain Cancel, exclude Unauthorized and not be a timeout. The payload observation rejects a delivered frame. A's settled egress notes contain no 32-byte notice before reconnect. That log is a settlement observation, not a packet capture or a general full-ledger conservation test; no-handoff follows from the refusal source ordering as well.

B then receives an actual new 32-byte 0xA5 frame and records a matching egress notice. A's publisher and both B sessions remain open during bounded probes. A's setup count decreases by exactly one, its end_pull advances by one, its false edge advances by one, and B's setup count is unchanged. Idempotent cleanup source supports the observed exactly-once deltas; the fixture does not exhaust all schedules.

After disarm, a fresh A reader on the same publisher receives the cached 0xA5 first. Only then does the fixture create and require the later 0xB6 frame. That distinguishes cache replay from new publisher progress. The new reader remains open and A again has a 32-byte egress notice. Disarm is a fixture policy toggle, not production credit refill or bounded quota accounting.

Disabled behavior remains structurally unchanged: no observer means untracked successful reserve, so the newly retained gate is never fired by quota refusal. Existing admission defaults and release logic are untouched. This is source inspection, not a new disabled-baseline runtime test. The patch's indentation at the stats clone is cosmetic and does not block this scratch proof.

## Independent verification and runtime provenance

Archived upstream `4a6f522483168ace392718d68b58a402533c897d` from the local cargo git database into a fresh temporary directory. Read all 28 moq patches from the exact target, matched working bytes and compared them byte-for-byte with `b8ee277b`. All are unchanged. Applied the frozen order from [reviewed6638ea](reviewed6638ea.md), followed by post-reserve-abort with -p1, using patch --batch --fuzz=0: no offsets, fuzz or rejects.

Reconstructed the target product file and applied mjolnir-lite06-iroh.patch with -p0, then mjolnir-iroh-quota-gate.patch with -p1, also without offsets, fuzz or rejects. Independently matched SHA-256:

- Product patch: `75f9b4951ace18acc3ac0161604490a045b455b75058435e5a588deb5ef05d2b`.
- Fixture: `6a85cb681bb8c573a31cc63625fe8dfce0b39b988ae55e2489ac92d8ce0469aa`.

Runtime remains builder-reported in [iroh-quota-abort.md](../spikes/iroh-quota-abort.md): Framework, rustc 1.98.1, one offline cargo job, RUSTUP_TOOLCHAIN unset, target /tmp/moq-hook-target. Command: cargo test --offline --test iroh_quota_abort -- --test-threads=1. Final window 2026-12-01T07:44:47Z–07:45:25Z, CARGO_STATUS=0, one passing test in 5.74s. The earlier error-type and cached-frame failures remain disclosed. Logs and build inputs were not independently authenticated; no heavy build, remote runtime or dependency download was performed here. Review documentation passes git diff --check.

## Disposition

Move only the Iroh weak-abort row from landed/open to narrowly accepted in the finite index. Preserve all 28 accepted moq patches and the production source pin. Negotiated datagram failure/size-rejection composition with verified-owner accounting and unaffected traffic remains next; bounded export/debt retention and enforcement remain later. No duplicate known-N matrix, full-meter acceptance, carry, fold, close or deploy.
