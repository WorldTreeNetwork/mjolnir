# Fresh narrow review of 02c7682f: negotiated datagram composition

**ACCEPT the WebTransport lite-06 verified-owner composition with a labeled pre-send injection.** Send back any broader claim of an actual transport Err, an idle third handoff, Iroh datagram coverage, or completed feasibility. Keep `mjolnir-rurh.4` open. Phase C can be scoped, but the full finite feasibility matrix is not yet accepted; this review authorizes no implementation, pin movement, closure or deployment.

Exact target `02c7682ff2fa7d4d855265f2e28cbf3d4d9d70fb`. Fresh review sub-agent, no children. Repository/OpenSpec instructions, bd prime, bead and preceding accepted rows read. Changes are review docs, evidence disposition and an additive bead comment only.

## What composes

The fixture verifies signed JWT roots with `web_grant`, holds admitted sessions through SetupHold, and derives a shared account from the full 32-byte owner. The client version vector and relay restriction both select moq-lite-06. A connected remote publisher creates and appends to a datagram track; this is not relay-local injection via local_datagrams. Two independent readers complete `info()` before append. Info completion establishes answered requests, not the exact moment a DatagramSend is constructed; the disclosed first red run demonstrates that distinction.

The book requires exactly one ingress reserve/commit of 32, two egress reserves of 32, one egress release of 32 and one egress commit of 32, each at range 0, with no ingress release or settlement. The successful reader checks actual 32-byte 0xA5 payload, not a sent counter. All three connection-closed probes time out at 400ms and admitted sessions remain at least three. They are bounded observations, not indefinite liveness or post-teardown cleanup assertions.

Source in the clean postimage supports these counts: model/datagram.rs:335–360 reserves ingress before push and commits only on success; lite/publisher.rs:2969–2974 delegates before poll_recv; model/datagram.rs:677–693 skips local egress billing when delegated. DatagramSend::send reserves payload length, not encoded wire length, then either releases the injected permit or calls the transport and commits on Ok. Meter::forward consumes the permit notice and does not re-credit an exhausted permit. Outstanding zero here is callback-count conservation with equal 32-byte amounts, supported by that source; Book is not a production ledger or a receipt-indexed audit.

Precision limits: the fixture has no second-owner connection, so its note's second-owner isolation statement was not a new runtime assertion. `payload_of` maps timeout, None and receive Err to a miss; the green assertion does not specifically require Elapsed. The earlier red observation reports a timeout. Those limits do not invalidate one delivered payload and one non-delivery with matching release and open sessions.

## Injection is not a transport Err

The successor branches after reserve and BEFORE `session.send_datagram`, releases, and returns Ok. It emulates the accounting outcome; the actual transport error branch is bypassed, including its dropped diagnostic. The arm identifies one construction but is not consumed on first send: all later payloads on that id would be injected too. Exactly one release is proved for this one payload, not a general one-shot injector.

The accepted c6cc42da scripted test remains the proof that an actual scripted `send_datagram` Err reaches the original release arm, including Drop. This composition adds verified auth, real WT negotiation/ingress and unaffected peer payload delivery; it neither repeats nor upgrades that scripted test into a real adapter failure. Size rejection before reserve, reserve refusal, and a queue accepting with Ok while dropping remain distinct and frozen in their earlier rows. No new negotiated size-rejection run is present.

## Three ids versus two recorded permits

The note's conclusion that one construction “did not send” does not follow. NEXT/LOG live process-wide in moq-net and `alloc_handoff` runs for every DatagramSend, including the client publisher's upstream send. Only the relay has the observer. In stats.rs:3109–3112 an unobserved client reserve yields an untracked permit and no Book callback. Thus the ordinary topology has an upstream sender plus two relay senders: three constructions can send with only two observed egress reservations. Construction also precedes poll_recv, so a constructed sender need not send immediately.

The red ids `[1,2,3]` do not label session, direction, tracked status, or send outcome; the green run only includes ids in a failure message. Consequently specific attribution of id 3 remains an evidence gap, not evidence of a permit leak, and not proof of an unused object. No tracked permit leak or double local take appears in the required final vectors. The remote ingress and one downstream delivery also rule out successfully injecting away the sole upstream payload in the passing run.

Minimal resolution is a bounded trace on the next targeted datagram job: tag construction with role/session, tracked account, send attempt and outcome, and correlate reserve/commit/release by receipt. Print it on success. Show the upstream untracked sender and two tracked relay sends, or account for any truly idle construction and its lifecycle. No exhaustive scheduler matrix or rerun of frozen rows is needed. This is diagnostic provenance still open, not a demonstrated source bug.

## Iroh and finite phase-C readiness

Shared DatagramSend proves common ordering, not adapter equivalence. At pinned iroh-live 747b1bd, moq-transport-iroh/src/transport.rs:222–236 forwards bytes to the Iroh connection, ignores SendOptions and uses its maximum size directly. WT moq-tokio/src/quic/web/session.rs:304–331 prepends a session header, subtracts that header from max size and forwards scheduling options. Its driver maps connection, TooLarge and Unsupported errors; full-buffer acceptance is not Err. Different framing, MTU and scheduling semantics remain below the shared helper.

Minimal additional feasibility evidence is one targeted negotiated loopback Iroh datagram composition using the verified account: remote known-N ingress once, two reader demands, one explicitly labeled post-reserve injection, actual payload at the other peer, matching single release/commit, zero outstanding, no ingress refund or double local take, bounded open-connection checks. Include the tagged trace above in that job. Preserve the label that this is injection, not a real Iroh transport Err. A full adapter-failure claim would additionally require a deterministic actual adapter Err after reserve (with unaffected traffic); shared source and this injection cannot supply it. That broader claim is not required merely to close the explicitly injected composition row. Do not reopen accepted scripted size/error, Writer, FETCH, route or weak-abort rows.

Until the Iroh composition and diagnostic attribution are recorded and reviewed, do not call the entire finite matrix closed. Export, bounded debt retention and enforcement remain Phase C work, not proven outcomes. Phase C planning is ready with these finite carry-ins; unconditional feasibility acceptance and implementation authorization are not supplied here.

## Independent checks and provenance

Archived upstream 4a6f522483168ace392718d68b58a402533c897d from the local cargo git database into a new scratch directory. Applied the 27-patch order in reviewed6638ea.md, then post-reserve-abort and datagram-compose with -p1. All 29 applied with `patch --batch --fuzz=0`, no offsets, fuzz or rejects. The first 28 match target and prior accepted 8e1c1600 bytes exactly. Working patch bytes match the exact target. Independently matched:

- Compose patch SHA-256 `256fca66f52141b425818662c5b1064bef6a56ea1f0e0fc41105811aaf97750f`.
- Fixture SHA-256 `726670e0406c87f71944973cfbc4c12d5b5d7bb162f227e9549d4441cf57c4d2`.
- Frozen Iroh gate SHA-256 `75f9b4951ace18acc3ac0161604490a045b455b75058435e5a588deb5ef05d2b`.

Runtime is builder-reported only: Framework, rustc 1.98.1, one offline Cargo job, target /tmp/moq-hook-target, final window 2026-12-01T08:21:43Z–08:22:19Z, CARGO_STATUS=0, one test passed in 9.25s. Command: `cargo test --offline --test datagram_compose -- --test-threads=1 --nocapture`. Earlier red windows remain disclosed. Logs, binary and remote build inputs were not independently authenticated. No heavy build, remote runtime or dependency download here. Review docs pass git diff --check. Frozen source, fixtures, patches and prior accepted rows remain unchanged.
