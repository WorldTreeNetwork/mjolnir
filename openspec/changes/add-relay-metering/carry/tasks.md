# Carry tasks

Preparation. Do not check an activation task in this commit.

- [x] Read finalcheck `344b4cb5` and the parent decision on `mjolnir-rurh.4` (2026-12-01 09:09).
- [x] Record runtime versus fixture split, base hash, crate identity, license, rollback.
- [x] Record the production book, refill, debt, session enforcement, and snapshot rules from ADR 0021. The fixture Book is not that book.
- [x] Name acceptance tests that reuse accepted proofs. No new wire.
- [x] Ship `apply-evidence.sh` as the 31-overlay evidence check. It is not the shipping artifact.

Architecture review of exact `9b9304ea`: send-back `10c20c7d`, `../reviews/review9b9304ea-architecture-advise.md`. Scoped hook feasibility is unchanged.

- [x] C1 amended: repository-contained runtime patch over the public base, full source closure, one webrtc path, artifact gate before any production Cargo change. No private fork.
- [x] C2 amended: conservation identity, slot release separate from reservation end, late settle once, snapshot does not erase, live and parked caps, checked overflow.
- [x] C3 amended: parent `design.md` lines 172–182 are the export contract. This summary is subordinate.
- [x] Fresh architecture accept of exact `eb88c59b528ae96d7c07ab08c0c5ead95e616e55`: `../reviews/revieweb88c59b-architecture-advise.md`. C1–C3 accepted; retained-live overflow refusal and cancellation saturation tradeoff recorded. Construction/artifact/product gates below remain open.
- [x] Parent authorization to construct `carry/runtime.patch`. Recorded in [`artifact.md`](artifact.md). This checkbox is construction, not artifact acceptance.
- [x] Clean-CI artifact record accepted. Production Cargo still unchanged until the following task. Reconciled 2026-12-02: `review7c5e6da2-materialization.md`, accepted for activation (`7fb9b922`).
- [x] Product wiring acceptance for phase `owner_book`. `mint_iroh` stays the partial phase. No deploy in that change. Reconciled 2026-12-02: `review13f96fd5-product-successor.md` (`51fa5b66`).
