# Independent finalcheck of exact 5e37a0dd

**Verdict: READY for scoped hook feasibility. S1 and S2 are resolved; no remaining finding blocks the finite matrix accepted in `80e5a965`.** This accepts the isolated hook probe only, not Phase C production implementation, dependency carry, a pin change, payload buckets, snapshot/export, closure, fold or deployment. `mjolnir-rurh.4` stays open.

Parent-requested review sub-agent, no children. Exact target `5e37a0dd23a227a859ef05c81c7478273bc733a0`. This review independently reconstructs and inspects the source. It does **not** rely on the independence claim in builder-added `efd271ab` / `review5e37a0dd.md`; parent had no review-thread provenance for that claim. That note is retained as history, not used as independent acceptance evidence. Repository/OpenSpec instructions, bd prime and `.4` read. Only review documentation, existing tasks and an additive bead comment change.

## Independent source verification

Archived local Cargo Git object `4a6f522483168ace392718d68b58a402533c897d` into a fresh private temporary directory. Applied all 31 overlays below with `patch --batch --fuzz=0`, with zero offsets, fuzz or rejects. Each patch matches its exact target blob and working artifact. The first 30 additionally match `cf83d67b` byte-for-byte. No product checkout, source pin or frozen patch was edited.

S1: reconstructed `rs/moq-net/src/lite/publisher.rs:3074–3099` gates receipt creation, the whole `note_permit` statement, the entire injected conditional (release/outcome/early return), and each success/error `note_outcome` statement on `spike-fixture`. The real `send_datagram` at 3089, `note_sent`, `meter.datagram`, `meter.commit`, and real-error `note_dropped` / `meter.release` remain unconditional. The field, construction, initializer and Drop instrumentation are also gated (2995, 3002, 3015, 3108); `lib.rs:145` gates the module. `Cargo.toml:41` declares `spike-fixture = []`, without adding it to defaults. Thus feature-off removes the missing-module/field/local references without removing real handoff/accounting. The injection remains pre-send after reservation, not an actual adapter Err.

S2: reconstructed `datagram_compose.rs:85–88` exports `handoff_ids() -> Vec<u64>` by projecting `row.id` from `handoff_rows()`. `HandoffRow.id` is public u64 at 26; rows are cloned under the existing lock at 81–82. The accessor preserves the retained fixture call at `datagram-compose.rs:353`, its ordering and bounded trace source. It adds no independent journal or accounting path. Both retained fixture files are byte-identical to the prior target.

The two green compilation results remain **builder-reported**, not independently rerun or authenticated: feature-off `cargo check -p moq-net --offline --lib --features async`, CHECK_STATUS=0, 2026-12-01T08:59:52Z–09:00:10Z; retained WT `cargo test --offline --no-run --test datagram_compose`, NORUN_STATUS=0, 09:00:10Z–09:01:00Z. The latter is compile-only. Source verification above closes this narrow review; no heavy build, behavioral rerun, remote runtime or dependency download was performed.

## Accepted boundary and task reconciliation

Carry forward `reviewcf83d67b.md`'s complete finite index without widening it: moq-lite-06 on exercised QUIC WebTransport and loopback Iroh bindings, verified owner roots, registry-free observation, stream/FETCH and delegated datagrams at their stated scripted/injected seams. An accepted handoff is not universal peer receipt. Public-network/relay-mode Iroh, WebSocket, IETF, other lite versions and alternate bindings are not established. The trace is bounded single-run instrumentation, not a production receipt ledger.

Phase B's staged mint/local Iroh work was accepted at exact `3cf09e91171880528a06fd3836a34c7b67bd509c` by review commit `1943cb47d525c7b986ecec3414d0d0ee3725ae86` (`2026-11-28-3cf09e9-code-review.md`). This is partial mint_iroh acceptance behind the disabled flag, excluding WT admission, payload/pulls and export. It is not newly re-reviewed here.

The stale R1 proof/review-owed phrases are superseded by `reviewca725278.md`'s bounded R1/R2 accept and `review01bb4b09.md`'s held-query acceptance. R3 publisher guarding is accepted in `review8da8b6b2.md`; fresh scale-less delivery in `reviewfb1ce987.md`; timed conversion/retention and queue repairs culminate in `reviewaeb28012.md`. Preserve their schedule, origin and None-as-MILLI limits. The task's isolated Phase C probe can now be checked as scoped feasibility; that checkbox is not Phase C implementation acceptance. Payload-bucket and snapshot/export tasks remain unchecked. Existing implementation/configuration obligations remain on `.4`.

## Exact artifact manifest

All names below expand to `spikes/moq-4a6f52248-<name>.patch`. Apply in this order to upstream `4a6f522483168ace392718d68b58a402533c897d`; strip column is the patch `-p` value. This is an evidence bundle, not a ready-to-vendor production patch.

| Order | Name | Strip | Bytes | SHA-256 |
|---|---|---|---|---|
| 1 | hook | 1 | 106211 | `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852` |
| 2 | wt-setup | 0 | 29938 | `fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e` |
| 3 | fanout | 0 | 27211 | `f8bcd9873461ecf7984b5985940a07af88b7f4fa8e12af0a58112d9629cc9873` |
| 4 | refusal | 0 | 17831 | `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81` |
| 5 | datagram-send | 0 | 12484 | `c6cc42dae3e937dbe9ec48a693ff1c44d72c00993c245dffa265b27b12cc30c6` |
| 6 | chunk-remainder | 0 | 6274 | `a385d6570cd3a74b5aac3a6e59e3561fa3ed45f85f9321d61ad37fc0b77c520d` |
| 7 | canon-scatter | 0 | 6114 | `892a88ce8d7f5e503a2d5205c7d1fb33c135eaebd46e419f3646834588463458` |
| 8 | admission-guard | 0 | 8284 | `a344f99c582556adef04d70b823890ec4aefed428c2fbecfa92b298225d68fa2` |
| 9 | report-barrier | 0 | 2651 | `d1f0c71a019f308b15c5088e7238bcec467e818075591b3318ec075df21ab798` |
| 10 | observer-terminal | 0 | 2094 | `19b47dce45a48052290817d86395a6fc17c2076dd78b318fb1c7c2eb97bcab31` |
| 11 | account-owner | 0 | 4040 | `68b65c9ea7502118b024ef88d5076c7faede6b100275e3a37136b0388c13b506` |
| 12 | lite06-profile | 0 | 2362 | `50d677cebb4e2b8886bfd371c43f14c8b987fb722a154d6aa1660525b455ecec` |
| 13 | quota-abort | 0 | 5681 | `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904` |
| 14 | pull-slot | 0 | 1195 | `f03bbb409d9dcb9f349cd1edf82ac4889adaf4094f2026c891641175dd287aad` |
| 15 | pull-refusal | 0 | 4528 | `9efab9724abe3e8182ab10ec64bf231c59843988fd2373d0117a3cd31ad1c97d` |
| 16 | pull-gate | 0 | 22834 | `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8` |
| 17 | pull-proof | 1 | 11348 | `e069c4cc804557a13df624b7a5b39d15dfbccaa8c3dc0b830f2719e185698f6b` |
| 18 | resolving-hold | 1 | 7929 | `389c294220c1b9cba3fbe2dbbfe9790d5a6323cc5c1a55f8dc978e35674bb603` |
| 19 | datagram-guard | 1 | 7356 | `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f` |
| 20 | datagram-demand | 1 | 6844 | `c1e2367a905eba41be1f4e6bde32dc6edbbd90d5519700137850f94571778add` |
| 21 | datagram-route-note | 1 | 7044 | `0104ae4a8434f49cfb860bce941af3556c9ff6e019bf84e8da45a1705ab859a4` |
| 22 | datagram-route-scale | 1 | 510 | `b712443ea1d07ed74fce64cfab4e1672fec05b5407231d6f652b5b4e29f6e5d2` |
| 23 | datagram-route-adopt | 1 | 1479 | `97b19725849ed41735515428bdabf1f0702b8b32da037edb636c6a861bab0162` |
| 24 | datagram-route-pending | 1 | 16539 | `e6586bbcb44350caa0713b0c75aa1423660bf48e5c218d628f8296d6e07dd643` |
| 25 | datagram-route-replace | 1 | 9953 | `2e6b2260e6955f3a02b1e18f8f7b44644d5cea2f96a01187746cd06b20145f5e` |
| 26 | model-chunk | 1 | 5342 | `5fc3079d723fafb77a3e34e5e696eb0ba9d5245e7e0930c862dbc4be8b25413e` |
| 27 | partial-fetch | 1 | 12742 | `9687184fc82b7a6b37ac73363150bc3e0721fead647a7044858d88c16caa3e06` |
| 28 | post-reserve-abort | 1 | 6967 | `8303b4d8b70dd16c32786146c58e357b9d4a6af09802f1bcc06ce849faac4b62` |
| 29 | datagram-compose | 1 | 3634 | `256fca66f52141b425818662c5b1064bef6a56ea1f0e0fc41105811aaf97750f` |
| 30 | datagram-iroh | 1 | 6511 | `2daf63cc7dfce859b978845802b5503d3ea590617faeec913980883e15f13d5e` |
| 31 | fixture-compat | 1 | 1497 | `e2b448e92d40b2b9e6255316dcb40532571c2b445bcabb4e519a3d44bf0188e8` |

Companion artifacts below are independently hash-matched to the exact target and `cf83d67b`; relay overlays are manifest identity only in this finalcheck, not a new relay application/build claim. Their established recipes and acceptance remain in the linked evidence.

| Artifact under spikes/ | SHA-256 |
|---|---|
| datagram-compose.rs | `726670e0406c87f71944973cfbc4c12d5b5d7bb162f227e9549d4441cf57c4d2` |
| datagram-compose-iroh.rs | `05a08cf9d3849da2b87cc0211c0cd270cfa5d14afcb5a7a936e955b1e9e80ad1` |
| mjolnir-admission-observe.patch | `9e4026776283cbba155ef604bfa473ed85c75ac0b4cdec7443c742d0f31c765e` |
| mjolnir-account-owner.patch | `d33850750cb193991f26417b17bdb4e03a26b0487676643692e01389c5ed258a` |
| mjolnir-lite06-iroh.patch | `c87c324b46c43d34b14d7027d06b80863ddc171034bc116870e05e6226658aa4` |
| mjolnir-iroh-quota-gate.patch | `75f9b4951ace18acc3ac0161604490a045b455b75058435e5a588deb5ef05d2b` |

## Concrete carry-next handoff

The next artifact is the parent's dependency-carry decision, using this exact manifest and `reviewcf83d67b.md`'s finite index. Record the chosen upstream base and reviewed production delta separately from scratch fixtures/instrumentation; identify removal or feature-gating of test-only hooks, enforce the supported profile before listeners, preserve disabled behavior, and name observer/account/admission ownership and supported consumer bindings. Do not blindly carry all 31 patches: they contain scripted proof drivers, instrumentation and historical superseded changes. No carry choice is made or authorized by this finalcheck.

After that separate decision, the existing implementation obligations are bounded owner/room state, serialized checked residue/refill and configuration transitions, zero-residue new-work refusal, retained outstanding/debt bounds with late settlement, session-scoped enforcement/wiring and bounded cumulative snapshot/export. Preserve no eviction/fresh reconnect burst, generation/complete-snapshot rules and byte/count/queue budgets. These are existing product obligations, not a new hook-test wishlist. No accepted behavioral row is reopened.

Validation: exact-target/frozen artifact comparisons, clean 31-overlay application and source inspection; documentation `git diff --check`. Other lanes' untracked files and stashes preserved.
