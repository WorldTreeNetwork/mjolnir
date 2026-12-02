# Fresh review of fb1ce987 and route-scale successor 2dde4721

**Verdict: SEND-BACK route-scale correctness; ACCEPT the narrow scale-less R3 fresh-delivery evidence. Complete R3 and the full meter remain open.** The accepted publisher admission guard is unchanged; this is not a request to repeat that proof.

Reviewed exact `fb1ce98763887d51b86aa38432be5043c2b30053`, successor `2dde47218a20efd825d50f9d9671d3e8e5bcd5c4`, failed `0af4cf5b`, instrumented red, demand/route instrumentation, fixture, prior `506ff8fb`, repository/OpenSpec instructions and mjolnir-rurh.4. Review doc and bead only. No source, pin, task-checkbox, closure or deployment changes.

## Blocking finding — high: preserving the provisional scale discards real timed metadata

The successor's `producer.info().timescale` is **not the negotiated wire scale**. The guard's client change creates this producer with `Info::default()` and registers `None` before the stream answers (`lite/subscriber.rs:2982–2984` in the reconstructed tree). The later answer now ignores its info and re-registers that same immutable, scale-less producer. Thus this path always remains scale-less, including for genuine timed lite-05/06 tracks.

`DatagramSend::new` uses `version.wire_timescale(info.timescale)`; `Stamp::wire` converts a timed timestamp to that wire scale and sends its value (`lite/publisher.rs:4392–4401`). `route_datagram` uses the route's scale to decode that value, then inserts it (`lite/subscriber.rs:911–959`). `datagram::Info::rescale` and `Producer::push` require a scale-less timestamp to equal the sequence (`model/datagram.rs:114–118,357–365`). Concrete source-derived counterexample: a timed datagram with sequence 0 and timestamp 1000 at MILLI is valid on the sender, but this route decodes unscaled(1000) and rejects it as TimestampMismatch. If timestamp happens to equal sequence, insertion succeeds with the wrong scale-less meaning. Neither outcome preserves timed delivery/conversion.

The recorded red precisely identifies the scale-less case: same producer token, legacy route, sequence/timestamp 1, decoded E1, producer None versus route MILLI. Keeping None fixes that case without rewriting bytes or sequence. It does **not** establish the broader assertion that producer scale is always the correct decode scale. Lite-05/06's synthetic MILLI for scale-less tracks and real timed MILLI are ambiguous from that metadata alone; a repair must make its compatibility policy explicit rather than silently classify all early accepts as scale-less.

Required successor evidence: exercise the actual early-registration/late-answer path with real timed info and timestamps deliberately different from sequences, including a non-MILLI scale to check numeric conversion and returned timestamp scale/value. Cover metadata arriving before first payload and after preexisting payload/history. Retain the scale-less D5/E1 case. A test that directly seeds `subscriber.datagrams` with a matching timed producer (the existing `route_datagram_delivers_to_its_subscription`) bypasses this defect. Do not solve it by removing TimestampMismatch validation, rewriting timestamps to sequence, or replacing a producer while abandoning the held consumer/history. This finding concerns the client change excluded from the prior narrow publisher-guard acceptance, not a reversal of that guard acceptance.

## R3 evidence now supported within its scale-less scope

The fixture at `pull-lifetime.rs:1040–1201` establishes real independent tone demand and receives D5 before opening audio. The demand lease is attached to actual publisher `SubscribeServe::Datagrams`; the stream lease belongs to actual `Subscription`. RAII removes each lease on destruction, not on a client-side drop notification. The fixture first observes audio live, then drops groups and waits until audio is absent while tone remains. Only then does it append E1 and require exact receipt from the original held `live.recv()` within two seconds. This repairs the previous missing relay teardown barrier and fresh-delivery assertion.

It subsequently receives D6 while another same-owner session gets terminal refusal, with no extra begin/end. It opens independent `after` demand after stream teardown and receives E2. After dropping tone, the corrected fixture waits for tone's lease to leave while after remains; dropping after then yields exactly `[true, false]`, one end, zero held slots and one begin. These support the requested local-origin transition, cap and final-release row, not remote-origin datagram-only lookup or every fallback schedule.

The reported runtime is one Framework filtered pass, 0.09s, 14 filtered, CARGO_STATUS=0, 2026-12-01T03:59:45Z–04:00:19Z. This review did not rerun it. `sent=1` means only `send_datagram` Ok; route `insert_ok` and held-consumer recv are separate boundaries. The earlier timeout and instrumented TimestampMismatch remain useful failed evidence, not passes.

## Route ownership, late info and history

Legacy routing resolves subscribe id to `(path, track name)` inside its Subscriber/session. Audio's SharedDatagrams therefore cannot replace tone's route. `register_shared` replaces that key's entry with a clone of the supplied producer. In this successor the retained producer/channel and already inserted D5 history survive the update. The diagnostic token identifies the shared State address across these live clones; it is not an owner identity or durable identifier across allocation reuse. Actual cleanup uses `is_clone` channel identity, including `unregister_shared`, deferred `end_datagrams`, and SharedDatagrams teardown, so an old producer's cleanup does not delete a newer channel's entry.

Registration itself remains an unconditional insertion, not a token-checked compare-and-swap. Source does not establish a new cross-owner overwrite in this fixture: maps are session-local, name/path keys separate audio and tone, and SharedDatagrams creation declines an already served datagram track. The successor changes only the scale argument, not these ownership rules. Any repair that replaces a producer on late info must explicitly preserve attached consumers/history and the existing identity-checked cleanup; changing one clone's Info is not a coherent metadata transition because Producer clones copy Info. No replacement/history regression test is claimed by the marker pass.

The demand watch is process-global, keyed for reporting by id/name, and the fixture predicates match names rather than asserting id 1. In this isolated filtered test, the observed tone is the original admitted request: no second tone request exists before E1 and the refused request never arms a lease. This supports the recorded id-1 evidence, but must not be represented as safe concurrent multi-session instrumentation. Route notes are capped at 16 and retained across reset_counts; the reported fresh-process run avoids stale-note ambiguity. These are scratch diagnostics, not a production-observability acceptance.

## Independent verification and disposition

Reconstructed exact upstream `4a6f522483168ace392718d68b58a402533c897d` from local Cargo Git objects. All 22 overlays apply in historical order with `patch --batch --fuzz=0`, without rejects. No heavy build or remote runtime was run. SHA-256:

- accepted guard: `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f` (unchanged);
- demand: `c1e2367a905eba41be1f4e6bde32dc6edbbd90d5519700137850f94571778add`;
- route-note: `0104ae4a8434f49cfb860bce941af3556c9ff6e019bf84e8da45a1705ab859a4`;
- route-scale: `b712443ea1d07ed74fce64cfab4e1672fec05b5407231d6f652b5b4e29f6e5d2`;
- fixture: `2ca7ce423beee915485b55dd6f694aace2b187015460709fc7473efa8b283a59`.

Carry the timed-route repair/control on existing open mjolnir-rurh.4. Preserve accepted R1/R2, publisher guard and the now-supported narrow scale-less transition evidence. Complete R3, full meter, dependency carry and product pin acceptance remain ungranted. No duplicate guard proof is needed.
