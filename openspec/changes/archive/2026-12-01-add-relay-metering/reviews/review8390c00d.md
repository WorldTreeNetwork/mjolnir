# Narrow independent review of 8390c00d

**Verdict: ACCEPT the corrected verified-owner account composition increment.** No source repair requested for this narrow proof. The first-eight-byte mapping in `72376b44` remains rejected; full-key `8390c00dace5a416daad0170c3eb4c657918bab4` fixes it. Keep `mjolnir-rurh.4` open. This is not full-meter acceptance, a production carry decision, or mixed-transport payload proof.

Fresh review sub-agent, no children. Read AGENTS/OpenSpec instructions, bd prime, `.4` and its recent review/builder comments, account-owner note/fixture and both overlays, product authentication/admission source, and `8827e8f8`'s finite gate. Wrote only this review and a bead comment.

## Independent checks

Reconstructed affected upstream files from local git objects at `4a6f522483168ace392718d68b58a402533c897d`. All ten frozen patches are byte-identical to `8827e8f8`. Hook (`-p1`), wt-setup, fanout, refusal, datagram-send, chunk-remainder, canon-scatter, admission-guard, report-barrier, observer-terminal and account-owner (remaining `-p0`) apply sequentially using `patch --batch --fuzz=0`, without offsets, fuzz or rejects.

Product admission-observe applies cleanly to exact `8390c00d` product files. The small account-owner export hunk is rejected by this Mac's `patch`; `git apply -p0 --check` and `git apply -p0` both succeed on the same reconstructed result. This is not a claim that every patch utility accepts the short hunk. The resulting export includes the existing product `owner_of_root`.

Working fixture, note and both account-owner overlays match their exact commit blobs:

- Fixture: `54a15bfeab838ebc1c0f6029fdad8d50b83770e57dbb3bf0f4490db45a06cd64`.
- Note: `f8a27bd319107603a2eb572b19d5c0179fe5ff0e0cd17b7726c2b163e2beee74`.
- Moq overlay: `68b65c9ea7502118b024ef88d5076c7faede6b100275e3a37136b0388c13b506`.
- Product export: `d33850750cb193991f26417b17bdb4e03a26b0487676643692e01389c5ed258a`.

Extracted the unchanged OwnerTable implementation and its unit test into a standalone local `rustc --test` harness: **1 passed, 0 failed**. No Cargo/dependency build, remote runtime access or runtime log retrieval. The note's Framework Rust 1.98.1 offline run, 2026-11-30T20:17:26Z–20:17:58Z, **2 passed in 1.77s**, remains builder-reported; this review does not independently authenticate the remote binary's inputs or replay its network test.

## Identity and fail-closed path

The fixture signs EdDSA claims and supplies only the public verification key to its decider. That decider calls product `web_grant`, hence `assess`: algorithm filter, `keys.verify`, profile/root validation, then `grant_from`, which copies `claims.root` into the validated grant. It retains the lease producer. Reconstructed cluster `scope` obtains `lease.token()` and passes `token.root.as_str()` to the observer callback; `token.label` exists only in the unused registry fallback closure. Both publisher and subscriber receive clones of these stats, including the scope_session path. There is no `charge_known`, manually assigned receipt account, or hand settlement standing in for network traffic.

The installed callback runs product `owner_of_root`, decodes the already canonical 32-byte owner, and locks the same captured `Arc<Mutex<OwnerTable>>` for every connection. BTreeMap compares all 32 bytes. Existing-owner lookup precedes both capacity and checked counter advancement; new owners get distinct opaque IDs starting at 1, never eviction/reuse. At cap, an existing owner still works and a new owner fails without insertion. At `u64::MAX`, checked_add fails before insertion or mutation. The unit test covers those boundaries, including owners equal through byte 30 and different at byte 31.

With both observer and callback installed before traffic, Some(id) constructs `Session::observer_account`, never NEXT_ACCOUNT; None becomes Unmapped and Forbidden, never a synthetic fallback. Source proves this refusal composition; table-full/overflow are tested locally, not driven through a saturated live relay. The malformed signed root is rejected by assess before grant/callback allocation and before any recorded charge. It is not a live callback-None test.

One wording correction to the note: an assess-accepted root **can** reach Unmapped when the bounded table or ID space is exhausted. Parser agreement only rules out an identity-parse mismatch. That capacity refusal is desired, not a defect. The fixture's no-alias guarantee is for its one installed table/book across callbacks and sessions. The public setters permit replacement; resetting the table while keeping live book state, or later mixing the synthetic fallback namespace with this book, is not proven safe and is not done here. Preserve startup installation/lifetime ownership when carrying this into product code.

## Exactly what the traffic fixture asserts

Before traffic, the fixture preassigns A and B through the same table used by the callback. This gives expected opaque IDs; it does not stamp those IDs into network notices. Each signed root establishes a real WT publisher and subscriber, announces a track, writes one 32-byte 0xA5 frame, and reads/verifies that payload. WebSocket is disabled for these positive transfers. A's protected, open and wide roots produce exactly three recorded ingress notices whose amount is 32; B, with the same first eight owner bytes but a different byte 31, produces exactly one on its distinct ID. No charged ID outside A/B is allowed; table length stays two. Both owners' admission session counts eventually return to zero.

Book records non-egress commit and egress settle notices separately. The assertions count 32-byte ingress notices, **not** total ingress bytes across every notice size, and do not require any egress notice or an exact egress byte/count total. The all-accounts assertion constrains any egress notices that do appear, but is not a positive egress settlement assertion. Accept verified-account wiring on both directions by source and the stated ingress identity evidence on real traffic. Do not claim exact end-to-end egress metering from this fixture. There is no quota exhaustion here; B is positive traffic isolation by identity, not continued traffic during A refusal. No Iroh, mixed-transport payload, negotiated protocol matrix, or real late-ACK lifetime composition is added. The earlier shared Admission and terminal lifetime acceptances stand at their own seams.

## Finite gate after this increment

Row 1 of `reviewbbe809e6.md` now has the verified-owner observer binding and protected/open/wide/malformed plus other-owner real-traffic evidence, within the WT/ingress scope above. Do not reopen the accepted permit, Writer, fanout/fetch/datagram helper, canonicalization, shared Admission, report-barrier or retained Terminal rows.

The remaining feasibility rows are still the same four groups: pull/refusal lifetime (including controlled shared-owner first/last race and partial-fetch accounting); live datagram transport composition (reader rejection/send failure and unaffected traffic, without equating queue drops with Err); remaining meaningful model/payload branches (large multi-chunk exhaustion, over-burst, post-reserve revalidation, actual parked-operation cancellation); and a tested or enforced finite supported-protocol boundary. Refer to the prior finite reconciliation for precise distinctions and already accepted subcases.

Bounded production meter/room state, residue/configuration transitions, outstanding/debt retention, cumulative bounded export, and the explicit dependency carry decision remain subsequent obligations. Neither this review nor the builder's two-test result closes `.4`, changes the production pin, or authorizes deployment. Other working files, targets and stashes were preserved.
